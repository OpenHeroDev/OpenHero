//! Bevy UI layout and widget builders for the Preferences window.
//!
//! The window follows SWTOR's own Preferences window and uses its art through
//! `retail_ui`: the categories in the left panel, the page in the right one
//! with amber headings above framed boxes, the footer (`CANCEL` and `DEFAULT`
//! at the left, `OK` and `APPLY` at the right), and the tabs at the bottom
//! (`GAME`, `KEY BINDINGS`, `ADDONS`).

use bevy::prelude::*;
use bevy::text::LetterSpacing;
use bevy::ui::FocusPolicy;
use flash_hud::menubar::MenubarConfig;
use flash_hud::options::OptionControlKind;
use input::options::{ActionRule, CombatStyle};
use input::{Binding, Modifiers, PadButton, Profile, Source};

use crate::addon_runtime::AddonCatalog;

use super::super::retail_ui::{
    CANNOT_PAY, DISABLED, HEADING, Look, Part, PointerState, RetailControl, RetailLabel, SIZE_BODY,
    SIZE_HEADING, SIZE_SMALL, Style, TEXT, VALUE, widgets,
};
use super::super::ui_theme;
use super::addons_page;
use super::menubar_ui;
use super::model::{
    FeatureCategory, GameCategory, KeyBindCapture, KeyBindCategory, KeyBindProfileKind,
    PreferencesSnapshot, PrefsTab, SidebarItem, action_name, action_slots, format_binding,
    hold_for, keybind_rows, sidebar_items,
};
use super::{
    BoolId, DropdownId, PREFERENCES_ID, Pane, PrefAction, PreferencesState, PrefsContentScroll,
    PrefsPanel, PrefsRoot, PrefsScrollBar, PrefsSidebarScroll, SliderId, SliderTrack,
    TestingAction, default_question, dropdown_options, dropdown_window, format_slider, get_bool,
    get_slider, has_tactical_default, hold_question, page_target, sidebar_target_id, slider_spec,
    slider_target_id, tab_target_id,
};
use crate::menu_focus::symbols::{self, Role};
use crate::menu_focus::{Axis, Dir, MenuTarget, Neighbour, TargetId};

const FOOTER: &str = "footer";

/// The height of a list row, and of a row with a checkbox.
const ROW: f32 = 30.0;
/// The height of a button that SWTOR draws one line high.
const BUTTON: f32 = 22.0;
/// The height of a slider and of a list that opens, so that both line up in a
/// row.
const CONTROL: f32 = 27.0;
/// The widest that a slider or a list gets. It is what each of two columns has,
/// so a control with a row of its own is as wide as the others.
const CONTROL_WIDTH: f32 = 316.0;
/// The room between two controls, two columns, and a box and what is in it.
const GAP: f32 = 10.0;
/// The room between a control and its name or its description.
const LABEL_GAP: f32 = 4.0;
/// The room between two rows of checkboxes. A row is 8 higher than its box, so
/// this leaves [`GAP`] between two boxes.
const CHECK_GAP: f32 = 2.0;
/// The room between a checkbox's row and its description. The box ends 4 above
/// the lower edge of its row, which is [`LABEL_GAP`] already.
const CHECK_HINT_GAP: f32 = 0.0;
/// The room between two parts of a page.
const SECTION_GAP: f32 = 12.0;
/// The room between two buttons of one group.
const BUTTON_GAP: f32 = 12.0;
/// The width of the left panel.
const SIDEBAR_WIDTH: f32 = 300.0;
/// What the frame's lower edge covers of the window's inside. The frame does
/// not grow with the window, so these are the frame's own pixels.
const FRAME_EDGE: f32 = 24.0;

struct DrawCtx<'a> {
    state: &'a PreferencesState,
    style: Style,
    /// The length of one pixel of the window's frame.
    frame_px: f32,
}

impl DrawCtx<'_> {
    fn px(&self, v: f32) -> Val {
        self.style.px(v)
    }

    fn text(&self, text: &str, size: f32, colour: Color) -> (Text, TextFont, TextColor) {
        (
            Text::new(text),
            ui_theme::text_font(self.style.font.as_ref(), size * self.style.scale),
            TextColor(colour),
        )
    }
}

/// The state of a control. One that cannot be used gets no `Button`, so it
/// neither lights up nor takes a click.
pub(super) fn control_state(selected: bool, enabled: bool) -> RetailControl {
    RetailControl {
        selected,
        disabled: !enabled,
        pointer: (!enabled).then_some(PointerState::Up),
        ..default()
    }
}

/// The colour of a text beside a control.
fn text_colour(enabled: bool) -> Color {
    if enabled { TEXT } else { DISABLED }
}

pub(super) fn spawn_root(commands: &mut Commands) -> Entity {
    commands
        .spawn((
            PrefsRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(0.0),
                top: Val::Percent(0.0),
                width: Val::Percent(0.0),
                height: Val::Percent(0.0),
                flex_direction: FlexDirection::Column,
                overflow: Overflow::clip(),
                ..default()
            },
            GlobalZIndex(20),
            Visibility::Hidden,
        ))
        .id()
}

/// The room between the window's frame and the two panels. The frame covers a
/// different part of the window's inside at each edge. With these numbers the
/// same width is free on the left, at the top and on the right.
pub(super) fn root_padding(scale: f32) -> UiRect {
    UiRect {
        left: Val::Px(9.0 * scale),
        top: Val::Px(8.0 * scale),
        right: Val::Px(11.5 * scale),
        bottom: Val::ZERO,
    }
}

/// `frame_px` is the length of one pixel of the window's frame.
#[allow(clippy::too_many_arguments)]
pub(super) fn rebuild(
    commands: &mut Commands,
    root: Entity,
    state: &PreferencesState,
    catalog: Option<&AddonCatalog>,
    menubar: &MenubarConfig,
    font: Option<&Handle<Font>>,
    bold: Option<&Handle<Font>>,
    scale: f32,
    frame_px: f32,
) {
    let ctx = DrawCtx {
        state,
        style: Style::new(scale.clamp(0.35, 2.0), font.cloned(), bold.cloned()),
        frame_px,
    };
    let Some(draft_state) = state.draft.as_ref() else {
        return;
    };
    let snap = &draft_state.draft;
    let custom_pages = &snap.custom_pages;
    let items = sidebar_items(state.tab, custom_pages);

    commands.entity(root).despawn_children();
    commands.entity(root).with_children(|parent| {
        // The two panels (the categories and the page).
        parent
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Row,
                ..default()
            })
            .with_children(|body| {
                build_sidebar(body, &ctx, &items);
                build_content_pane(body, &ctx, snap, catalog, menubar);
            });

        // Footer row (Cancel/Default on left, OK/Apply on right).
        build_footer(parent, &ctx, draft_state.dirty);

        // Bottom tab strip (GAME, KEY BINDINGS, ADDONS).
        build_tab_strip(parent, &ctx);

        if let Some((capture, press)) = state.held_button() {
            build_hold_question(parent, &ctx, capture, press, &snap.pad_profile);
        }
    });
}

/// Covers the window and asks whether an action gets a hold of the gamepad
/// button that the player held down for it, or a press of that button.
fn build_hold_question(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    capture: &KeyBindCapture,
    press: &Binding,
    pad: &Profile,
) {
    let (action, button) = (action_name(capture.action), format_binding(press));
    let other = |binding: &Binding| {
        let other = pad.binds.get(binding).filter(|a| **a != capture.action);
        other.map(|other| action_name(*other))
    };
    let hold = hold_for(pad, capture.action, press);
    let mut text = match &hold {
        Ok(_) => format!("{action} can start with a hold of {button}, or with a press of it."),
        Err(other) => format!(
            "You held {button} down for longer. It has no room for a hold, because {} starts \
             at the press.",
            action_name(*other)
        ),
    };
    if let Ok(hold) = &hold {
        if let Some(other) = other(press) {
            text += &format!(" A press is {other} now, and stays that if you choose the hold.");
        }
        if let Some(other) = other(hold) {
            text += &format!(" A hold is {other} now.");
        }
    }
    let answer = |label| answer_target(&hold_question(), label);
    parent
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.65)),
            // The page behind it takes no clicks.
            FocusPolicy::Block,
        ))
        .with_children(|cover| {
            widgets::panel(
                cover,
                &ctx.style,
                Node {
                    width: ctx.px(430.0),
                    max_width: Val::Percent(92.0),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: ctx.px(GAP),
                    padding: UiRect::all(ctx.px(18.0)),
                    ..default()
                },
                Part::SubWindow,
                Look::default(),
            )
            .with_children(|panel| {
                panel.spawn(ctx.text("Hold or press?", SIZE_HEADING, HEADING));
                panel.spawn((
                    ctx.text(&text, SIZE_BODY, TEXT),
                    TextLayout::justify(Justify::Center),
                ));
                panel
                    .spawn(Node {
                        flex_direction: FlexDirection::Row,
                        column_gap: ctx.px(BUTTON_GAP),
                        margin: UiRect::top(ctx.px(4.0)),
                        ..default()
                    })
                    .with_children(|btns| {
                        if hold.is_ok() {
                            spawn_footer_btn(
                                btns,
                                ctx,
                                &format!("HOLD {button}"),
                                true,
                                PrefAction::TakeHeldButton { hold: true },
                                answer("hold").click("Use a hold").first(),
                            );
                        }
                        let press = answer("press").click("Use a press");
                        spawn_footer_btn(
                            btns,
                            ctx,
                            &format!("PRESS {button}"),
                            true,
                            PrefAction::TakeHeldButton { hold: false },
                            if hold.is_ok() { press } else { press.first() },
                        );
                        spawn_footer_btn(
                            btns,
                            ctx,
                            "CANCEL",
                            true,
                            PrefAction::DropHeldButton,
                            answer("cancel").click("Cancel"),
                        );
                    });
            });
        });
}

/// The focus starts on the page that is open.
fn sidebar_target(item: &SidebarItem, active: bool) -> MenuTarget {
    let target = MenuTarget::new(PREFERENCES_ID, sidebar_target_id(item))
        .in_list("sidebar")
        .click("Open page");
    if active { target.first() } else { target }
}

/// A button of the footer. The rows of a page that are scrolled out of view
/// lie behind the footer and the tabs, so the way down is given by name.
fn footer_target(ctx: &DrawCtx, label: &str) -> MenuTarget {
    MenuTarget::new(PREFERENCES_ID, TargetId::of(FOOTER, label))
        .in_list(FOOTER)
        .neighbour(Dir::Down, Neighbour::To(tab_target_id(ctx.state.tab)))
}

/// An answer to the question with this window.
fn answer_target(question: &str, label: &str) -> MenuTarget {
    MenuTarget::new(question, TargetId::of("answers", label)).in_list("answers")
}

fn build_sidebar(parent: &mut ChildSpawnerCommands, ctx: &DrawCtx, items: &[SidebarItem]) {
    let panel = Node {
        width: ctx.px(SIDEBAR_WIDTH),
        height: Val::Percent(100.0),
        flex_shrink: 0.0,
        padding: UiRect {
            left: ctx.px(16.0),
            top: ctx.px(31.0),
            right: ctx.px(16.0),
            bottom: ctx.px(18.0),
        },
        ..default()
    };
    let mut panel = widgets::panel(
        parent,
        &ctx.style,
        panel,
        Part::PreferencesLeft,
        Look::Normal,
    );
    panel.insert(PrefsPanel(Pane::Sidebar));
    panel.with_children(|panel| {
        panel
            .spawn((
                PrefsSidebarScroll,
                ScrollPosition(Vec2::new(0.0, ctx.state.sidebar_scroll_y)),
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    // The glow of the first row reaches above it.
                    padding: UiRect::top(ctx.px(6.0)),
                    overflow: Overflow::scroll_y(),
                    ..default()
                },
            ))
            .with_children(|side| {
                for (idx, item) in items.iter().enumerate() {
                    let before = idx.checked_sub(1).map(|i| &items[i]);
                    let heading = item
                        .heading()
                        .filter(|h| before.and_then(|b| b.heading()) != Some(h));
                    if let Some(heading) = heading {
                        side.spawn((
                            ctx.text(heading, SIZE_BODY, HEADING),
                            Node {
                                // With a margin, its width would be less than
                                // nothing while the window has no size yet, and
                                // Bevy stops the game for that.
                                padding: UiRect {
                                    // The names in the rows begin here too.
                                    left: ctx.px(23.5),
                                    top: ctx.px(if before.is_some() { 14.0 } else { 0.0 }),
                                    right: Val::ZERO,
                                    bottom: ctx.px(5.0),
                                },
                                flex_shrink: 0.0,
                                ..default()
                            },
                        ));
                    }
                    let active = ctx.state.sidebar == *item;
                    widgets::list_row(
                        side,
                        &ctx.style,
                        Node {
                            width: Val::Percent(100.0),
                            height: ctx.px(ROW),
                            flex_shrink: 0.0,
                            ..default()
                        },
                        Part::ListRow,
                        &item.label(),
                        RetailControl::selected(active),
                    )
                    .insert((
                        sidebar_target(item, active),
                        PrefAction::SelectSidebar(item.clone()),
                    ));
                }
            });
        // The bar shows only while there is something to scroll.
        let bar = ctx.state.sidebar_bar;
        widgets::scroll_bar(
            panel,
            &ctx.style,
            Node {
                position_type: PositionType::Absolute,
                top: ctx.px(37.0),
                right: ctx.px(8.0),
                bottom: ctx.px(18.0),
                width: ctx.px(16.0),
                display: if bar.shown < 1.0 {
                    Display::Flex
                } else {
                    Display::None
                },
                ..default()
            },
            false,
            bar,
        )
        .insert(PrefsScrollBar(Pane::Sidebar));
    });
}

fn build_content_pane(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
    catalog: Option<&AddonCatalog>,
    menubar: &MenubarConfig,
) {
    let panel = Node {
        flex_grow: 1.0,
        flex_basis: Val::Px(0.0),
        min_width: Val::Px(0.0),
        height: Val::Percent(100.0),
        // SWTOR's two panels overlap by the glow at their edges.
        margin: UiRect::left(ctx.px(-3.0)),
        flex_direction: FlexDirection::Row,
        column_gap: ctx.px(GAP),
        // The same width is free inside the panel's rim at the left, at the
        // right and at the bottom. The corners at the top are cut, so the
        // scroll bar needs a little more there.
        padding: UiRect {
            left: ctx.px(18.0),
            top: ctx.px(37.0),
            right: ctx.px(21.0),
            bottom: ctx.px(22.0),
        },
        ..default()
    };
    let mut panel = parent.spawn((panel, PrefsPanel(Pane::Page)));
    panel.with_children(|pane| page_art(pane, ctx));
    panel.with_children(|pane| {
        pane.spawn((
            PrefsContentScroll,
            ScrollPosition(Vec2::new(0.0, ctx.state.scroll_y)),
            Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_width: Val::Px(0.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::axes(ctx.px(2.0), ctx.px(2.0)),
                row_gap: ctx.px(SECTION_GAP),
                overflow: Overflow::scroll_y(),
                ..default()
            },
        ))
        .with_children(|scroll| match &ctx.state.sidebar {
            SidebarItem::Game(GameCategory::Graphics) => build_graphics_page(scroll, ctx, snap),
            SidebarItem::Game(GameCategory::ControlsCamera) => {
                build_controls_page(scroll, ctx, snap);
            }
            SidebarItem::Game(GameCategory::UserInterface) => {
                build_ui_page(scroll, ctx, snap);
            }
            SidebarItem::Game(GameCategory::Nameplates) => {
                build_nameplates_page(scroll, ctx, snap);
            }
            SidebarItem::Game(GameCategory::Sound) => build_sound_page(scroll, ctx),
            SidebarItem::Game(GameCategory::SocialChat) => build_social_page(scroll, ctx),
            SidebarItem::Game(GameCategory::Testing) => build_testing_page(scroll, ctx, snap),
            SidebarItem::KeyBind(cat) => build_keybinds_page(scroll, ctx, snap, *cat),
            SidebarItem::AddonsInstalled => {
                addons_page::build_page(
                    scroll,
                    catalog,
                    &ctx.state.addons,
                    ctx.style.font.as_ref(),
                    ctx.style.scale,
                );
            }
            SidebarItem::Feature(FeatureCategory::Menubar) => {
                let Style { scale, font, .. } = &ctx.style;
                menubar_ui::build_embedded_page(scroll, menubar, font.as_ref(), *scale);
            }
            SidebarItem::Feature(cat) => build_feature_page(scroll, ctx, snap, *cat),
            SidebarItem::CustomPage { tab, page } => {
                build_custom_page(scroll, ctx, snap, tab, page);
            }
        });
        widgets::scroll_bar(
            pane,
            &ctx.style,
            Node {
                width: ctx.px(16.0),
                height: Val::Percent(100.0),
                flex_shrink: 0.0,
                ..default()
            },
            false,
            ctx.state.page_bar,
        )
        .insert(PrefsScrollBar(Pane::Page));
    });
}

/// The panel behind the page. SWTOR's panel has a second box at its bottom for
/// a description, which no page here uses. The art is drawn twice, and each
/// drawing is cut off: the upper one under the page's own box, and the lower one
/// above the outer rim. Together they are a panel without the second box.
fn page_art(pane: &mut ChildSpawnerCommands, ctx: &DrawCtx) {
    /// How much of the panel's lower edge comes from the lower drawing.
    const RIM: f32 = 8.0;
    /// How far the upper drawing would reach below the panel.
    const BELOW: f32 = 38.0;
    /// The art hangs over its node by no more than this.
    const OVER: f32 = 4.0;
    /// The lower drawing is tall enough for both boxes of the art.
    const LOWER: f32 = 200.0;

    let absolute = Node {
        position_type: PositionType::Absolute,
        min_width: Val::ZERO,
        min_height: Val::ZERO,
        left: ctx.px(-OVER),
        right: ctx.px(-OVER),
        overflow: Overflow::clip(),
        ..default()
    };
    let upper = Node {
        top: ctx.px(-OVER),
        bottom: ctx.px(RIM),
        ..absolute.clone()
    };
    let lower = Node {
        bottom: ctx.px(-OVER),
        height: ctx.px(RIM + OVER),
        ..absolute.clone()
    };
    let inside = Node {
        left: ctx.px(OVER),
        right: ctx.px(OVER),
        overflow: Overflow::visible(),
        ..absolute
    };
    let upper_art = Node {
        top: ctx.px(OVER),
        bottom: ctx.px(-(RIM + BELOW)),
        ..inside.clone()
    };
    let lower_art = Node {
        bottom: ctx.px(OVER),
        height: ctx.px(LOWER),
        ..inside
    };
    for (cut, art) in [(upper, upper_art), (lower, lower_art)] {
        pane.spawn(cut).with_children(|cut| {
            widgets::panel(cut, &ctx.style, art, Part::PreferencesRight, Look::Normal);
        });
    }
}

fn build_footer(parent: &mut ChildSpawnerCommands, ctx: &DrawCtx, dirty: bool) {
    let immediate = ctx.state.sidebar.is_immediate();
    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: ctx.px(BUTTON_GAP),
            height: ctx.px(44.0),
            padding: UiRect::horizontal(ctx.px(9.0)),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|footer| {
            if ctx.state.confirm_default {
                footer
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        column_gap: ctx.px(BUTTON_GAP),
                        ..default()
                    })
                    .with_children(|bar| {
                        bar.spawn(ctx.text(
                            "Reset all options on the current page to default values?",
                            SIZE_BODY,
                            HEADING,
                        ));
                        bar.spawn(Node {
                            flex_direction: FlexDirection::Row,
                            column_gap: ctx.px(BUTTON_GAP),
                            ..default()
                        })
                        .with_children(|btns| {
                            spawn_footer_btn(
                                btns,
                                ctx,
                                "YES, RESET",
                                true,
                                PrefAction::FooterConfirmDefaultYes,
                                answer_target(&default_question(), "yes").click("Reset the page"),
                            );
                            spawn_footer_btn(
                                btns,
                                ctx,
                                "CANCEL",
                                true,
                                PrefAction::FooterConfirmDefaultNo,
                                answer_target(&default_question(), "no")
                                    .click("Cancel")
                                    .first(),
                            );
                        });
                    });
                return;
            }

            footer
                .spawn(Node {
                    flex_direction: FlexDirection::Row,
                    column_gap: ctx.px(BUTTON_GAP),
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|left| {
                    spawn_footer_btn(
                        left,
                        ctx,
                        "CANCEL",
                        true,
                        PrefAction::FooterCancel,
                        footer_target(ctx, "cancel").click("Cancel"),
                    );
                    if !immediate {
                        spawn_footer_btn(
                            left,
                            ctx,
                            "DEFAULT",
                            true,
                            PrefAction::FooterDefault,
                            footer_target(ctx, "default").click("Reset the page"),
                        );
                    }
                });

            // What the last change on the Key Bindings page did to other
            // actions. It has to show wherever the page is scrolled to.
            let binds = matches!(ctx.state.sidebar, SidebarItem::KeyBind(_));
            if let Some(warning) = ctx.state.keybind_warning.as_ref().filter(|_| binds) {
                footer
                    .spawn(Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        min_width: Val::ZERO,
                        max_height: Val::Percent(100.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        overflow: Overflow::clip(),
                        ..default()
                    })
                    .with_child((
                        ctx.text(warning, SIZE_BODY, CANNOT_PAY),
                        TextLayout::justify(Justify::Center),
                    ));
            }

            footer
                .spawn(Node {
                    flex_direction: FlexDirection::Row,
                    column_gap: ctx.px(BUTTON_GAP),
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|right| {
                    spawn_footer_btn(
                        right,
                        ctx,
                        "OK",
                        true,
                        PrefAction::FooterOk,
                        footer_target(ctx, "ok").click("Save and close"),
                    );
                    if !immediate {
                        spawn_footer_btn(
                            right,
                            ctx,
                            "APPLY",
                            dirty,
                            PrefAction::FooterApply,
                            footer_target(ctx, "apply").click("Save"),
                        );
                    }
                });
        });
}

fn spawn_footer_btn(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    label: &str,
    enabled: bool,
    action: PrefAction,
    target: MenuTarget,
) {
    widgets::button(
        parent,
        &ctx.style,
        Node {
            min_width: ctx.px(40.0),
            height: ctx.px(BUTTON),
            padding: UiRect::horizontal(ctx.px(9.0)),
            flex_shrink: 0.0,
            ..default()
        },
        Part::ButtonPlain,
        label,
        // APPLY keeps its place for the gamepad while it is disabled.
        RetailControl::disabled(!enabled),
    )
    .insert((action, target));
}

/// The room under the tabs: what the frame's lower edge covers, and the same
/// distance from it as in SWTOR.
fn tabs_bottom(scale: f32, frame_px: f32) -> Val {
    Val::Px(FRAME_EDGE * frame_px + 8.0 * scale)
}

fn build_tab_strip(parent: &mut ChildSpawnerCommands, ctx: &DrawCtx) {
    /// The height of a tab, and how far the selected one reaches above the line.
    const TAB: f32 = 28.0;
    const ABOVE: f32 = 3.0;
    /// The height of the dark band over the line.
    const BAND: f32 = 5.0;

    parent
        .spawn(Node {
            height: ctx.px(TAB),
            // The line goes from one side of the window's frame to the other.
            margin: UiRect {
                left: ctx.px(-7.0),
                right: ctx.px(-8.0),
                bottom: tabs_bottom(ctx.style.scale, ctx.frame_px),
                ..default()
            },
            padding: UiRect::left(ctx.px(2.0)),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::End,
            column_gap: ctx.px(1.0),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|strip| {
            // The tabs hang from a bright line with a dark band over it. The
            // selected tab covers the line, so that it is open to the page
            // above. SWTOR has both as the lower edge of its footer, and the
            // colours are read from a screenshot.
            for (top, height, colour) in [
                (ABOVE - BAND, BAND, Color::srgb_u8(0x03, 0x48, 0x6B)),
                (ABOVE, 1.0, Color::srgb_u8(0x28, 0xA4, 0xE1)),
            ] {
                strip.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        right: Val::Px(0.0),
                        top: ctx.px(top),
                        height: ctx.px(height),
                        ..default()
                    },
                    BackgroundColor(colour),
                    ZIndex(1),
                ));
            }
            for tab in PrefsTab::ALL {
                let selected = ctx.state.tab == tab;
                widgets::tab(
                    strip,
                    &ctx.style,
                    Node {
                        min_width: ctx.px(142.0),
                        height: ctx.px(if selected { TAB } else { TAB - ABOVE }),
                        padding: UiRect::horizontal(ctx.px(16.0)),
                        flex_shrink: 0.0,
                        ..default()
                    },
                    Part::TabBottom,
                    tab.label(),
                    RetailControl::selected(selected),
                )
                .insert((
                    ZIndex(if selected { 2 } else { 0 }),
                    PrefAction::SelectTab(tab),
                    MenuTarget::new(PREFERENCES_ID, tab_target_id(tab))
                        .in_list("tabs")
                        .click("Open tab")
                        .neighbour(Dir::Up, Neighbour::To(TargetId::of(FOOTER, "cancel"))),
                ));
            }
        });
}

// ---------------------------------------------------------------------------
// Shared section & widget primitives
// ---------------------------------------------------------------------------

/// An amber heading above a framed box.
fn section_card(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    title: &str,
    build: impl FnOnce(&mut ChildSpawnerCommands),
) {
    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: ctx.px(LABEL_GAP),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|section| {
            widgets::heading(section, &ctx.style, Node::default(), title);
            let frame = Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(ctx.px(GAP)),
                row_gap: ctx.px(GAP),
                flex_shrink: 0.0,
                ..default()
            };
            widgets::panel(section, &ctx.style, frame, Part::ContentFrame, Look::Normal)
                .with_children(build);
        });
}

fn checkbox_grid(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
    items: &[(&str, BoolId, bool)],
) {
    let cols: u16 = if items.len() >= 6 { 3 } else { 2 };
    parent
        .spawn(Node {
            display: Display::Grid,
            width: Val::Percent(100.0),
            grid_template_columns: RepeatedGridTrack::flex(cols, 1.0),
            column_gap: ctx.px(GAP),
            row_gap: ctx.px(CHECK_GAP),
            align_items: AlignItems::Center,
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|grid| {
            for (label, id, enabled) in items {
                draw_checkbox(grid, ctx, label, get_bool(snap, id), id.clone(), *enabled);
            }
        });
}

fn draw_checkbox(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    label: &str,
    checked: bool,
    id: BoolId,
    enabled: bool,
) {
    let mut row = widgets::checkbox(
        parent,
        &ctx.style,
        Node {
            width: Val::Percent(100.0),
            min_width: Val::Px(0.0),
            min_height: ctx.px(ROW),
            column_gap: ctx.px(GAP),
            flex_shrink: 0.0,
            ..default()
        },
        // The widget's own text does not break into lines.
        "",
        control_state(checked, enabled),
    );
    row.with_child((
        // Bevy gives a text with a least width of 0 no width at all.
        ctx.text(label, SIZE_BODY, text_colour(enabled)),
        RetailLabel,
    ));
    if enabled {
        let target = page_target(TargetId::of("switch", format!("{id:?}")));
        let target = target.click(if checked { "Turn off" } else { "Turn on" });
        row.insert((target, PrefAction::ToggleBool(id)));
    }
}

/// Whether the off balance rule could do anything beside the other rules.
/// Blocking or bash puts an enemy off balance, and only a heavy attack uses it.
pub(super) fn off_balance_works(gp: &input::options::Gameplay) -> bool {
    gp.action_light_heavy && (gp.action_block || gp.action_bash)
}

/// Whether a bash can be made. The attack button bashes only out of a block, and
/// a key of its own always does.
pub(super) fn bash_works(snap: &PreferencesSnapshot) -> bool {
    let key = |p: &input::Profile| p.has_action(input::Action::Bash);
    snap.gameplay.action_block || key(&snap.kb_profile) || key(&snap.pad_profile)
}

/// Whether quickbars 1 and 2 can show in the tactical style. The ability wheel
/// hides them on each device that has a key for it.
pub(super) fn tactical_bars_work(snap: &PreferencesSnapshot) -> bool {
    let key = |p: &input::Profile| p.has_action(input::Action::AbilityWheel);
    !(snap.gameplay.ability_wheel && key(&snap.kb_profile) && key(&snap.pad_profile))
}

/// What an extra combat rule of the action style does, for its checkbox. The
/// numbers are the simulation's (`sim::action`).
pub(super) fn rule_text(rule: ActionRule) -> &'static str {
    match rule {
        ActionRule::Dodge => {
            "The dodge key rolls the character 4.5 metres. Attacks miss the character for the first 0.4 seconds of the roll. The character can roll every 2 seconds."
        }
        ActionRule::Block => {
            "Melee characters take 50% of the damage of weapon attacks from the front while they hold block. Each blocked hit costs 10 Force, energy or energy cells, or 1 Focus or Rage, or adds 10 heat. A character with 600 Force pays 30. A character without enough Focus or Rage borrows up to 3 points, and the next points they gain pay those back. A hit in the first 0.25 seconds of a block does 25% of its damage, costs nothing, and builds 1 Focus or Rage. Ranged characters aim with the same button instead."
        }
        ActionRule::LightHeavy => {
            "A tap of the attack button makes a light attack. Holding it for 1.2 seconds with a melee weapon, or 1.4 seconds with a ranged weapon, makes a full heavy attack that restores class resources."
        }
        ActionRule::Bash => {
            "Pressing attack while blocking hits an enemy within 3.5 metres and interrupts its cast. It has a cooldown of 3 seconds. It needs Blocking and a melee character, unless you give Bash its own key."
        }
        ActionRule::BreakFree => {
            "The break free key ends a stun or a knockdown. The character cannot be stunned or knocked down again for 4 seconds. It has a cooldown of 15 seconds."
        }
        ActionRule::OffBalance => {
            "Blocking an enemy's heavy blow or interrupting its cast with a bash puts it off balance for 5 seconds. A full heavy attack then deals 40% more damage and knocks it down. This rule needs light and heavy attacks, and blocking or bash."
        }
        ActionRule::Sprint => {
            "The sprint key makes the character 35% faster for up to 8 seconds. The character then has to rest for twice as long as they sprinted."
        }
        ActionRule::FreeAim => {
            "Attacks go where the crosshair points and need no target. They can hit another enemy, a wall, the ground or nothing. They still cost their resource and start their cooldown. Leaps and pulls need a target."
        }
        ActionRule::AimBonus => {
            "Ranged and tech attacks made while aiming have 5% more accuracy and 10% more critical chance. The character moves at 50% speed while aiming."
        }
        ActionRule::Headshots => {
            "An attack made with the crosshair on the target's head has 40% more critical chance."
        }
    }
}

/// Checkboxes with a line of text under each.
fn described_checkboxes(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
    items: &[(&str, BoolId, bool, &str)],
) {
    control_row(parent, ctx, |grid| {
        for (label, id, enabled, text) in items {
            described(grid, ctx, CHECK_HINT_GAP, text, |cell| {
                draw_checkbox(cell, ctx, label, get_bool(snap, id), id.clone(), *enabled);
            });
        }
    });
}

fn draw_slider(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
    label: &str,
    id: SliderId,
    enabled: bool,
) {
    let (min, max, step) = slider_spec(snap, &id);
    let val = get_slider(snap, &id);
    let frac = if (max - min).abs() > 1e-6 {
        ((val - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.0
    };

    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            max_width: ctx.px(CONTROL_WIDTH),
            min_width: Val::Px(0.0),
            flex_direction: FlexDirection::Column,
            row_gap: ctx.px(LABEL_GAP),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|col| {
            // SWTOR puts the name and the value above the two ends of the
            // track. Here they begin and end with the arrows, so that the
            // names of a slider and of a list in one column line up.
            col.spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                column_gap: ctx.px(6.0),
                flex_shrink: 0.0,
                ..default()
            })
            .with_children(|hdr| {
                hdr.spawn(ctx.text(label, SIZE_BODY, text_colour(enabled)));
                let colour = if enabled { VALUE } else { DISABLED };
                hdr.spawn((
                    ctx.text(&format_slider(&id, val), SIZE_BODY, colour),
                    TextLayout::no_wrap(),
                ));
            });

            col.spawn(Node {
                width: Val::Percent(100.0),
                height: ctx.px(CONTROL),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                flex_shrink: 0.0,
                ..default()
            })
            .with_children(|row| {
                spawn_stepper_btn(row, ctx, Part::SliderLeft, id.clone(), -1.0, enabled);
                let mut track = row.spawn((
                    Node {
                        flex_grow: 1.0,
                        min_width: Val::Px(0.0),
                        height: ctx.px(Part::SliderTrack.natural_size().y),
                        margin: UiRect::horizontal(ctx.px(2.0)),
                        // The knob's middle moves between the ends of this.
                        padding: UiRect::horizontal(ctx.px(7.0)),
                        ..default()
                    },
                    ctx.style.part(Part::SliderTrack),
                    BackgroundColor(ui_theme::INPUT_BG),
                    control_state(false, enabled),
                ));
                if enabled {
                    track.insert((
                        Interaction::None,
                        page_target(slider_target_id(&id)).adjust(Axis::Across),
                        SliderTrack {
                            id: id.clone(),
                            min,
                            max,
                            step,
                        },
                    ));
                }
                track.with_children(|track| {
                    track
                        .spawn(Node {
                            flex_grow: 1.0,
                            height: Val::Percent(100.0),
                            align_items: AlignItems::Center,
                            ..default()
                        })
                        .with_children(|inside| {
                            draw_ticks(inside, ctx, tick_count(min, max, step), enabled);
                            draw_knob(inside, ctx, frac, enabled);
                        });
                });
                spawn_stepper_btn(row, ctx, Part::SliderRight, id, 1.0, enabled);
            });
        });
}

/// How many parts the marks divide a slider's track into: one for each step,
/// or 20 if there are more steps than that.
fn tick_count(min: f32, max: f32, step: f32) -> u32 {
    let steps = if step > 0.0 {
        ((max - min) / step).round()
    } else {
        0.0
    };
    if (1.0..=20.0).contains(&steps) {
        steps as u32
    } else {
        20
    }
}

/// The marks on a slider's track. SWTOR draws them as thin lines in code, so
/// there is no art for them. Their colour is read from a screenshot.
fn draw_ticks(parent: &mut ChildSpawnerCommands, ctx: &DrawCtx, count: u32, enabled: bool) {
    let colour = Color::srgba(0.16, 0.42, 0.58, if enabled { 0.6 } else { 0.3 });
    for tick in 0..=count {
        parent.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(tick as f32 / count as f32 * 100.0),
                top: ctx.px(3.0),
                bottom: ctx.px(3.0),
                width: ctx.px(1.0),
                ..default()
            },
            BackgroundColor(colour),
        ));
    }
}

fn draw_knob(parent: &mut ChildSpawnerCommands, ctx: &DrawCtx, at: f32, enabled: bool) {
    let size = Part::SliderKnob.natural_size();
    parent.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Percent(at * 100.0),
            margin: UiRect::left(ctx.px(-size.x * 0.5)),
            width: ctx.px(size.x),
            height: ctx.px(size.y),
            ..default()
        },
        ctx.style.part(Part::SliderKnob),
        BackgroundColor(if enabled { VALUE } else { DISABLED }),
        control_state(false, enabled),
        Interaction::None,
    ));
}

/// An arrow at the end of a slider.
fn spawn_stepper_btn(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    part: Part,
    id: SliderId,
    dir: f32,
    enabled: bool,
) {
    let size = part.natural_size();
    let mut btn = parent.spawn((
        Node {
            width: ctx.px(size.x),
            height: ctx.px(size.y),
            flex_shrink: 0.0,
            ..default()
        },
        ctx.style.part(part),
        BackgroundColor(ui_theme::PILL_BG),
        control_state(false, enabled),
    ));
    if enabled {
        btn.insert((Button, PrefAction::StepSlider(id, dir)));
    }
}

fn draw_dropdown(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
    label: &str,
    id: DropdownId,
    enabled: bool,
) {
    let (cur_idx, items) = dropdown_options(snap, &id, ctx.state.window_size);
    let cur_label = items.get(cur_idx).cloned().unwrap_or_default();
    let is_open = enabled && ctx.state.open_dropdown.as_ref() == Some(&id);

    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            max_width: ctx.px(CONTROL_WIDTH),
            min_width: Val::Px(0.0),
            flex_direction: FlexDirection::Column,
            row_gap: ctx.px(LABEL_GAP),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|col| {
            col.spawn(ctx.text(label, SIZE_BODY, text_colour(enabled)));
            let mut btn = widgets::dropdown(
                col,
                &ctx.style,
                Node {
                    width: Val::Percent(100.0),
                    height: ctx.px(CONTROL),
                    flex_shrink: 0.0,
                    ..default()
                },
                // The text is a child of its own, because a long name must not
                // run over the arrow.
                "",
                control_state(is_open, enabled),
            );
            btn.with_children(|inside| {
                inside
                    .spawn(Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        min_width: Val::Px(0.0),
                        overflow: Overflow::clip(),
                        ..default()
                    })
                    .with_child((
                        ctx.text(&cur_label, SIZE_BODY, text_colour(enabled)),
                        TextLayout::no_wrap(),
                        RetailLabel,
                    ));
            });
            if enabled {
                let target = page_target(TargetId::of("list", format!("{id:?}")));
                btn.insert((
                    target.click("Open list"),
                    PrefAction::ToggleDropdown(id.clone()),
                ));
            }

            if is_open {
                widgets::dropdown_list(
                    col,
                    &ctx.style,
                    Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        padding: UiRect::axes(ctx.px(3.0), ctx.px(4.0)),
                        flex_shrink: 0.0,
                        ..default()
                    },
                )
                .with_children(|menu| {
                    for (idx, item) in items.iter().enumerate() {
                        let selected = idx == cur_idx;
                        let item_enabled = !(id == DropdownId::Upscaler
                            && input::options::UPSCALERS.get(idx) == Some(&"DLSS")
                            && !snap.dlss_available);
                        let mut row = widgets::dropdown_row(
                            menu,
                            &ctx.style,
                            Node {
                                width: Val::Percent(100.0),
                                height: ctx.px(ROW),
                                flex_shrink: 0.0,
                                ..default()
                            },
                            item,
                            control_state(selected, item_enabled),
                        );
                        if item_enabled {
                            let target = MenuTarget::new(
                                dropdown_window(&id).as_str(),
                                TargetId::of("choices", idx),
                            )
                            .in_list("choices")
                            .click("Choose");
                            row.insert((
                                if selected { target.first() } else { target },
                                PrefAction::SelectDropdown(id.clone(), idx),
                            ));
                        }
                    }
                });
            }
        });
}

/// A setting of SWTOR that OpenHero does not have yet.
fn draw_dimmed_stub(parent: &mut ChildSpawnerCommands, ctx: &DrawCtx, label: &str, value: &str) {
    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            min_width: Val::Px(0.0),
            min_height: ctx.px(ROW),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            column_gap: ctx.px(6.0),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|row| {
            row.spawn(ctx.text(label, SIZE_BODY, DISABLED));
            row.spawn(ctx.text(value, SIZE_SMALL, DISABLED));
        });
}

fn control_row(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    build: impl FnOnce(&mut ChildSpawnerCommands),
) {
    parent
        .spawn(Node {
            display: Display::Grid,
            width: Val::Percent(100.0),
            grid_template_columns: RepeatedGridTrack::flex(2, 1.0),
            column_gap: ctx.px(GAP),
            row_gap: ctx.px(GAP),
            align_items: AlignItems::Start,
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(build);
}

fn action_grid(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    cols: u16,
    build: impl FnOnce(&mut ChildSpawnerCommands),
) {
    parent
        .spawn(Node {
            display: Display::Grid,
            width: Val::Percent(100.0),
            grid_template_columns: RepeatedGridTrack::flex(cols, 1.0),
            column_gap: ctx.px(GAP),
            row_gap: ctx.px(GAP),
            align_items: AlignItems::Stretch,
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(build);
}

// ---------------------------------------------------------------------------
// Category pages
// ---------------------------------------------------------------------------

fn build_graphics_page(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
) {
    let gr = &snap.gameplay.graphics;
    let shadows_on = gr.shadows;
    let clutter_on = gr.ground_clutter;
    let upscaler_on = gr.upscaler != 0;
    let fsr_on = gr.upscaler() == input::options::UPSCALER_FSR;
    let dynamic_on = gr.dynamic_resolution_active();

    section_card(parent, ctx, "Display", |card| {
        control_row(card, ctx, |r| {
            draw_dropdown(r, ctx, snap, "Window Mode", DropdownId::WindowMode, true);
            draw_dropdown(r, ctx, snap, "Resolution", DropdownId::Resolution, true);
            draw_dropdown(r, ctx, snap, "Vertical Sync", DropdownId::VsyncMode, true);
            draw_slider(r, ctx, snap, "Frame Rate Limit", SliderId::FrameLimit, true);
            draw_slider(r, ctx, snap, "Full Screen Gamma", SliderId::Gamma, true);
        });
    });
    section_card(parent, ctx, "Quality", |card| {
        control_row(card, ctx, |r| {
            draw_dropdown(
                r,
                ctx,
                snap,
                "Graphics Quality Preset",
                DropdownId::GraphicsPreset,
                true,
            );
            draw_dropdown(
                r,
                ctx,
                snap,
                "Anti Aliasing",
                DropdownId::AntiAliasing,
                true,
            );
            draw_dropdown(
                r,
                ctx,
                snap,
                "Texture Anisotropy",
                DropdownId::Anisotropy,
                true,
            );
            draw_dropdown(
                r,
                ctx,
                snap,
                "Colorblind Filter",
                DropdownId::Colorblind,
                true,
            );
            draw_dropdown(
                r,
                ctx,
                snap,
                "Combat FX Quality",
                DropdownId::FxQuality,
                true,
            );
            draw_slider(r, ctx, snap, "Combat FX Limit", SliderId::FxLimit, true);
        });
        checkbox_grid(
            card,
            ctx,
            snap,
            &[
                ("Bloom", BoolId::Bloom, true),
                (
                    "Ambient Occlusion",
                    BoolId::AmbientOcclusion,
                    !gr.minspec_shaders,
                ),
                (
                    "Conversation Depth of Field",
                    BoolId::ConversationDepthOfField,
                    true,
                ),
                ("Simplified Shaders", BoolId::MinspecShaders, true),
                ("Hair & Cloth Physics", BoolId::ClothPhysics, true),
                ("Performance Overlay", BoolId::ShowPerfOverlay, true),
            ],
        );
    });
    section_card(parent, ctx, "Upscaling", |card| {
        control_row(card, ctx, |r| {
            draw_dropdown(r, ctx, snap, "Upscaler", DropdownId::Upscaler, true);
            draw_dropdown(
                r,
                ctx,
                snap,
                "Upscaling Quality",
                DropdownId::UpscaleQuality,
                upscaler_on && !dynamic_on,
            );
            draw_slider(
                r,
                ctx,
                snap,
                "Upscaling Sharpness",
                SliderId::UpscaleSharpness,
                upscaler_on,
            );
        });
        control_row(card, ctx, |r| {
            draw_checkbox(
                r,
                ctx,
                "Dynamic Resolution",
                gr.dynamic_resolution,
                BoolId::DynamicResolution,
                fsr_on,
            );
            draw_slider(
                r,
                ctx,
                snap,
                "Target Frame Rate",
                SliderId::DynamicResolutionFps,
                dynamic_on,
            );
        });
        note(
            card,
            ctx,
            "Dynamic Resolution draws the 3D world at 50% to 100% of the window's width and height. It changes the resolution by itself to hold the target frame rate. It needs FSR 1.0 as the upscaler, and Upscaling Quality is not used while it is on. An Auto target uses the frame rate limit. It uses the display's refresh rate instead when there is no limit or the limit is higher than the refresh rate. A target above the Frame Rate Limit counts as the limit. While Vertical Sync is set to On, a target above the display's refresh rate counts as the refresh rate. The Mailbox setting of Vertical Sync has no such cap for a target you choose.",
        );
    });

    section_card(parent, ctx, "Shadows & World", |card| {
        control_row(card, ctx, |r| {
            draw_dropdown(
                r,
                ctx,
                snap,
                "Shadow Quality",
                DropdownId::ShadowQuality,
                true,
            );
            draw_dropdown(
                r,
                ctx,
                snap,
                "Shadow Map Resolution",
                DropdownId::ShadowMapSize,
                shadows_on,
            );
            draw_slider(
                r,
                ctx,
                snap,
                "Shadow Cascades",
                SliderId::ShadowCascades,
                shadows_on,
            );
            draw_slider(
                r,
                ctx,
                snap,
                "Shadow Draw Distance",
                SliderId::ShadowDistance,
                shadows_on,
            );
            draw_dropdown(
                r,
                ctx,
                snap,
                "View Distance",
                DropdownId::ViewDistance,
                true,
            );
            draw_dropdown(r, ctx, snap, "Prop Detail", DropdownId::PropDetail, true);
            draw_dropdown(
                r,
                ctx,
                snap,
                "Grass Quality",
                DropdownId::GrassQuality,
                clutter_on,
            );
            draw_slider(
                r,
                ctx,
                snap,
                "Grass Render Distance",
                SliderId::GrassDistance,
                clutter_on,
            );
        });
        checkbox_grid(
            card,
            ctx,
            snap,
            &[
                ("Ground Clutter", BoolId::GroundClutter, true),
                (
                    "Smooth Shadow Edges",
                    BoolId::SmoothShadows,
                    shadows_on && !gr.minspec_shaders,
                ),
            ],
        );
    });
    section_card(
        parent,
        ctx,
        "SWTOR Engine Options (Unimplemented)",
        |card| {
            control_row(card, ctx, |r| {
                draw_dimmed_stub(r, ctx, "Shader Complexity", "Not Implemented");
                draw_dimmed_stub(r, ctx, "Character Level of Detail", "Not Implemented");
                draw_dimmed_stub(r, ctx, "Texture Atlasing", "Not Implemented");
                draw_dimmed_stub(r, ctx, "Tree Quality", "Not Implemented");
            });
        },
    );
}

fn build_controls_page(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
) {
    section_card(parent, ctx, "Combat & Gameplay", |card| {
        control_row(card, ctx, |r| {
            draw_slider(
                r,
                ctx,
                snap,
                "Ability Action Queue Window",
                SliderId::AbilityQueueMs,
                true,
            );
        });
        checkbox_grid(
            card,
            ctx,
            snap,
            &[
                ("Smart Camera", BoolId::SmartCamera, true),
                ("Auto-Target Closest Enemy", BoolId::AutoTargetClosest, true),
            ],
        );
    });
    section_card(parent, ctx, "Mouse", |card| {
        control_row(card, ctx, |r| {
            draw_slider(r, ctx, snap, "Mouse Look Speed", SliderId::MouseSpeed, true);
        });
        checkbox_grid(
            card,
            ctx,
            snap,
            &[("Invert Mouse / Look Y", BoolId::InvertY, true)],
        );
        control_row(card, ctx, |r| {
            draw_dimmed_stub(r, ctx, "Enable Camera Pivot", "Not Implemented");
            draw_dimmed_stub(r, ctx, "Invert Mouse Horizontal", "Not Implemented");
        });
    });
}

fn build_ui_page(parent: &mut ChildSpawnerCommands, ctx: &DrawCtx, snap: &PreferencesSnapshot) {
    section_card(parent, ctx, "Conversation Replies", |card| {
        described_checkboxes(
            card,
            ctx,
            snap,
            &[
                (
                    "Highlight Reply Text",
                    BoolId::ReplyHighlight,
                    true,
                    "The words of the selected reply turn gold. The lit piece of the reply wheel always shows which reply is selected, with and without this option.",
                ),
                (
                    "Light and Dark Side Signs",
                    BoolId::ReplySigns,
                    true,
                    "A reply that gives light or dark side points has the sign of that side in front of it. The middle of the reply wheel shows the sign of the selected reply.",
                ),
            ],
        );
    });
    section_card(parent, ctx, "HUD & Floating Combat Text", |card| {
        control_row(card, ctx, |r| {
            draw_dropdown(
                r,
                ctx,
                snap,
                "HUD Layout Profile",
                DropdownId::HudProfile,
                true,
            );
            draw_slider(r, ctx, snap, "Global HUD Scale", SliderId::HudScale, true);
        });
        note(
            card,
            ctx,
            "The HUD layout profile applies to every combat style that has no profile of its own. You choose the profile of a single combat style on the Interface page of the Addons tab.",
        );
        checkbox_grid(
            card,
            ctx,
            snap,
            &[("Enable Floating Combat Text", BoolId::FlytextEnabled, true)],
        );
        control_row(card, ctx, |r| {
            draw_slider(
                r,
                ctx,
                snap,
                "Floating Combat Text Scale",
                SliderId::FlytextScale,
                snap.gameplay.flytext,
            );
        });
    });
    section_card(parent, ctx, "Window Size", |card| {
        described_checkboxes(
            card,
            ctx,
            snap,
            &[(
                "Own Size for Windows",
                BoolId::OwnMenuScale,
                true,
                "The mission log, the inventory, the character sheet and the other windows get a scale apart from the HUD's. Without this option they follow the HUD scale.",
            )],
        );
        control_row(card, ctx, |r| {
            draw_slider(
                r,
                ctx,
                snap,
                "Window Scale",
                SliderId::MenuScale,
                snap.gameplay.menu_scale != 0,
            );
        });
        described_checkboxes(
            card,
            ctx,
            snap,
            &[(
                "Show Window Size Bars",
                BoolId::WindowSizeBars,
                true,
                "Adds a small size bar beside the close button of each window except the Options menu so you can drag to resize that window alone. Windows keep their saved sizes even when you turn the bars off. No window grows past the edge of the screen.",
            )],
        );
        let own = match ctx.state.own_sizes {
            _ if snap.one_window_size => return,
            0 => return,
            1 => "One window has a size of its own from that bar. It keeps it when the scale above changes.".to_string(),
            n => format!("{n} windows have a size of their own from that bar. They keep it when the scale above changes."),
        };
        note(card, ctx, &own);
        action_grid(card, ctx, 2, |r| {
            spawn_btn(
                r,
                ctx,
                "Give All Windows the Same Size",
                Part::ButtonPlain,
                PrefAction::OneWindowSize,
                true,
            );
        });
    });
    section_card(
        parent,
        ctx,
        "SWTOR Interface Options (Unimplemented)",
        |card| {
            control_row(card, ctx, |r| {
                draw_dimmed_stub(r, ctx, "Show Cooldown Text", "Not Implemented");
                draw_dimmed_stub(r, ctx, "Enable Movable Secondary Window", "Not Implemented");
            });
        },
    );
}

fn build_nameplates_page(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
) {
    section_card(parent, ctx, "Nameplate Visibility", |card| {
        checkbox_grid(
            card,
            ctx,
            snap,
            &[
                ("Show Player Nameplate", BoolId::NameplateShowSelf, true),
                (
                    "Show Friendly NPCs",
                    BoolId::NameplateShowFriendlyNpcs,
                    true,
                ),
                ("Show Enemy NPCs", BoolId::NameplateShowEnemyNpcs, true),
                ("Show Companion", BoolId::NameplateShowCompanion, true),
                ("Always Show Nameplates", BoolId::NameplateAlwaysShow, true),
                (
                    "Scale With Distance",
                    BoolId::NameplateScaleWithDistance,
                    true,
                ),
            ],
        );
    });
    section_card(parent, ctx, "Health Bars", |card| {
        let full = !snap.gameplay.nameplate_health_only_damaged;
        described_checkboxes(
            card,
            ctx,
            snap,
            &[
                (
                    "Show Health Bar Only When Damaged",
                    BoolId::NameplateHealthOnlyDamaged,
                    true,
                    "A nameplate has a health bar only while the character is missing health. An enemy that is your target or your focus target always has one.",
                ),
                (
                    "Friendly Health Bars",
                    BoolId::NameplateFriendlyHealthBar,
                    full,
                    "You, your companion and friendly characters keep their health bars at full health. This needs Show Health Bar Only When Damaged to be off.",
                ),
                (
                    "Enemy Health Bars",
                    BoolId::NameplateEnemyHealthBar,
                    full,
                    "Enemies keep their health bars at full health. This needs Show Health Bar Only When Damaged to be off.",
                ),
            ],
        );
    });
}

/// A line of plain text under a card's heading.
fn note(parent: &mut ChildSpawnerCommands, ctx: &DrawCtx, text: &str) {
    parent.spawn(ctx.text(text, SIZE_BODY, TEXT));
}

/// The smaller description under one control.
fn hint(parent: &mut ChildSpawnerCommands, ctx: &DrawCtx, text: &str) {
    parent.spawn(ctx.text(text, SIZE_SMALL, TEXT.with_alpha(0.75)));
}

/// One page of OpenHero's own features, under the `ADDONS` tab.
fn build_feature_page(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
    cat: FeatureCategory,
) {
    match cat {
        FeatureCategory::Combat => build_combat_page(parent, ctx, snap),
        FeatureCategory::Camera => build_camera_page(parent, ctx, snap),
        FeatureCategory::TacticalStyle => build_tactical_page(parent, ctx, snap),
        FeatureCategory::ActionStyle => build_action_page(parent, ctx, snap),
        FeatureCategory::LightsaberEffects => build_lightsaber_page(parent, ctx, snap),
        FeatureCategory::VisualEffects => build_visual_effects_page(parent, ctx, snap),
        FeatureCategory::Interface => build_interface_page(parent, ctx, snap),
        FeatureCategory::Gamepad => build_gamepad_page(parent, ctx, snap),
        // The content pane draws the menu bar's own page.
        FeatureCategory::Menubar => {}
    }
}

fn build_combat_page(parent: &mut ChildSpawnerCommands, ctx: &DrawCtx, snap: &PreferencesSnapshot) {
    let played = !ctx.state.draft.as_ref().is_some_and(|d| d.at_select);
    section_card(parent, ctx, "Combat Style", |card| {
        note(
            card,
            ctx,
            "Classic plays as SWTOR does. Action aims with a crosshair and can add extra combat rules. Tactical has a pause and a line of actions, as KOTOR does.",
        );
        control_row(card, ctx, |r| {
            draw_dropdown(r, ctx, snap, "Combat Style", DropdownId::CombatStyle, true);
        });
    });
    section_card(parent, ctx, "Combat Options", |card| {
        checkbox_grid(
            card,
            ctx,
            snap,
            &[
                ("Auto-Face Target", BoolId::AutoFaceTarget, true),
                ("Random Flurry Order", BoolId::RandomFlurry, true),
            ],
        );
    });
    section_card(parent, ctx, "Abilities", |card| {
        described_checkboxes(
            card,
            ctx,
            snap,
            &[(
                "Learn Abilities by Level",
                BoolId::AbilitiesByLevel,
                played,
                "A character has the abilities of their level and gets the others by levelling up, as in SWTOR. Without this option a character has every ability of their class from the start. Every character keeps their own choice, which you also make in the character creator.",
            )],
        );
    });
    section_card(parent, ctx, "Difficulty", |card| {
        control_row(card, ctx, |r| {
            draw_dropdown(r, ctx, snap, "Difficulty", DropdownId::Difficulty, played);
        });
        let whose = if played {
            "This is the difficulty of the character you are playing. Every character has their own."
        } else {
            "Every character has their own difficulty. You choose it in the character creator, and you change it here while you play the character."
        };
        note(
            card,
            ctx,
            &format!(
                "{whose} It sets the sliders below, and you can still move each one. They change how much damage attacks deal, from {}% to {}% of the normal amount. The less you and your companion deal, the longer enemies last. Damage from enemies includes attacks on your companion.",
                input::options::DAMAGE_SHARE_MIN,
                input::options::DAMAGE_SHARE_MAX,
            ),
        );
        control_row(card, ctx, |r| {
            for (label, id) in [
                ("Your Weapon Damage", SliderId::WeaponDamage),
                ("Your Force and Tech Damage", SliderId::PowerDamage),
                ("Your Companion's Damage", SliderId::CompanionDamage),
                ("Damage From Enemies", SliderId::EnemyDamage),
            ] {
                draw_slider(r, ctx, snap, label, id, played);
            }
        });
    });
    section_card(parent, ctx, "Ability Wheel", |card| {
        note(card, ctx, "The ability wheel works in every combat style.");
        described_checkboxes(
            card,
            ctx,
            snap,
            &[
                (
                    "Ability Wheel",
                    BoolId::AbilityWheel,
                    true,
                    "Holding the ability wheel key shows a ring of the quickbar abilities in their order, the other abilities, the usable items and the toggles. Letting go of the key uses the one that is lit. While this is on, the quick keys use the places of the wheel and not the quickbar, also when the wheel is closed. To rearrange the wheel, open it and click the right stick or the mouse wheel. The first two quickbars are hidden while this is on. They show again while the Abilities window or the Interface Editor is open.",
                ),
                (
                    "Slow Time While Open",
                    BoolId::AbilityWheelSlow,
                    snap.gameplay.ability_wheel,
                    "The game runs at 25% speed while the ability wheel is open.",
                ),
            ],
        );
        if snap.gameplay.ability_wheel && !snap.kb_profile.has_action(input::Action::AbilityWheel) {
            note(
                card,
                ctx,
                "The ability wheel has no key yet. Choose one on the Combat & Quickbar page of the key bindings.",
            );
        }
    });
}

fn build_tactical_page(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
) {
    section_card(parent, ctx, "Tactical Style", |card| {
        note(
            card,
            ctx,
            "These settings apply while Combat Style is set to Tactical. Swap Lower Corners puts the ability cards at the lower left. In the tactical style's default HUD layouts it also puts your character's frame at the lower right. Show Quickbars 1 & 2 works only with those default layouts, because every other layout decides for itself which quickbars it shows. It is dimmed while the Ability Wheel is on, because the wheel hides those quickbars.",
        );
        checkbox_grid(
            card,
            ctx,
            snap,
            &[
                ("Autoattack", BoolId::TacticalAutoAttack, true),
                (
                    "Show Quickbars 1 & 2",
                    BoolId::TacticalQuickbars,
                    has_tactical_default(snap) && tactical_bars_work(snap),
                ),
                ("Swap Lower Corners", BoolId::TacticalSwapCorners, true),
            ],
        );
    });
}

fn build_camera_page(parent: &mut ChildSpawnerCommands, ctx: &DrawCtx, snap: &PreferencesSnapshot) {
    section_card(parent, ctx, "First Person", |card| {
        described_checkboxes(
            card,
            ctx,
            snap,
            &[(
                "First Person View",
                BoolId::FirstPerson,
                true,
                "You look through your character's eyes and see their body, hands and weapons. Conversations and taxi rides keep their own camera. You can choose a key for it on the Movement & Camera page of the key bindings.",
            )],
        );
        control_row(card, ctx, |r| {
            for (label, id, text) in [
                (
                    "First Person Field of View",
                    SliderId::FirstPersonFov,
                    "This is how much you see from left to right.",
                ),
                (
                    "First Person Head Bob",
                    SliderId::FirstPersonBob,
                    "This is how much the camera moves with your character's steps. At 0% it stays calm. At 100% it moves as much as your character's body.",
                ),
            ] {
                described(r, ctx, LABEL_GAP, text, |cell| {
                    draw_slider(cell, ctx, snap, label, id, true);
                });
            }
        });
    });
    section_card(parent, ctx, "Classic & Tactical Styles", |card| {
        note(
            card,
            ctx,
            "A side offset over 0 moves the camera to the right, and one under 0 to the left. SWTOR's own camera has both at 0.",
        );
        control_row(card, ctx, |r| {
            draw_slider(
                r,
                ctx,
                snap,
                "Camera Side Offset",
                SliderId::CameraSideOffset,
                true,
            );
            draw_slider(
                r,
                ctx,
                snap,
                "Camera Vertical Offset",
                SliderId::CameraVerticalOffset,
                true,
            );
        });
    });
    section_card(parent, ctx, "Action Style", |card| {
        control_row(card, ctx, |r| {
            draw_slider(
                r,
                ctx,
                snap,
                "Shoulder Horizontal Offset",
                SliderId::ActionShoulderOffset,
                true,
            );
            draw_slider(
                r,
                ctx,
                snap,
                "Shoulder Vertical Offset",
                SliderId::ActionVerticalOffset,
                true,
            );
        });
        checkbox_grid(
            card,
            ctx,
            snap,
            &[
                ("Left Shoulder Camera", BoolId::ActionShoulderLeft, true),
                ("Dynamic Sprint/Dodge FOV", BoolId::ActionDynamicFov, true),
                ("Free Orbit Out of Combat", BoolId::ActionFreeOrbitOoc, true),
            ],
        );
    });
}

fn build_action_page(parent: &mut ChildSpawnerCommands, ctx: &DrawCtx, snap: &PreferencesSnapshot) {
    let gp = &snap.gameplay;
    section_card(parent, ctx, "Extra Combat Rules", |card| {
        note(
            card,
            ctx,
            "The settings on this page apply while Combat Style is set to Action. SWTOR has none of the rules below. Blocking uses the class's own resource. Rolling, bashing, breaking free and sprinting cost nothing, but the character has to wait before they can do them again.",
        );
        control_row(card, ctx, |r| {
            draw_dropdown(r, ctx, snap, "Preset", DropdownId::ActionPreset, true);
        });
        let rows = ActionRule::ALL.map(|rule| {
            let enabled = match rule {
                ActionRule::Bash => bash_works(snap),
                // Blocking counts as a way to bash, so this also covers it.
                ActionRule::OffBalance => off_balance_works(gp) && bash_works(snap),
                _ => true,
            };
            (
                rule.name(),
                BoolId::ActionRule(rule),
                enabled,
                rule_text(rule),
            )
        });
        described_checkboxes(card, ctx, snap, &rows);
    });
    section_card(parent, ctx, "Attacking", |card| {
        described_checkboxes(
            card,
            ctx,
            snap,
            &[
                (
                    "One Melee Swing per Click",
                    BoolId::ActionOneSwingPerPress,
                    true,
                    "Each click makes one swing of a melee character's basic attack. Hold the button to make all of them.",
                ),
                (
                    "One Shot per Click",
                    BoolId::ActionOneShotPerPress,
                    true,
                    "For classes that fight with blasters. Each click fires one shot of the basic attack. If you hold the button, the character keeps firing.",
                ),
                (
                    "Directional Melee Swings",
                    BoolId::ActionDirectionalSwings,
                    true,
                    "The movement keys choose which way a lightsaber swings in the basic attack. Only the look of the swing changes.",
                ),
                (
                    "Swings Hit Every Enemy",
                    BoolId::ActionBladeSweep,
                    true,
                    "A melee swing deals its damage to every enemy that the weapon touches, and not only to the target. Stuns and other effects of an attack still reach only the target.",
                ),
            ],
        );
    });
    section_card(parent, ctx, "Movement & Ground Abilities", |card| {
        described_checkboxes(
            card,
            ctx,
            snap,
            &[
                (
                    "Ground Abilities on the Target",
                    BoolId::ActionGroundOnTarget,
                    true,
                    "An ability that is placed on the ground lands on the current target at once, with no placement step.",
                ),
                (
                    "Double-Tap Roll Dodge",
                    BoolId::ActionDoubleTapDodge,
                    gp.action_dodge,
                    "Pressing a movement key twice quickly rolls the character that way. The dodge key works too. This needs Dodge rolls.",
                ),
                (
                    "Interact Key Also Takes Cover",
                    BoolId::ActionInteractCovers,
                    true,
                    "In the action camera, the Interact key also takes cover and leaves it. It uses what your crosshair is on first. The cover key keeps working.",
                ),
            ],
        );
        control_row(card, ctx, |r| {
            draw_dropdown(
                r,
                ctx,
                snap,
                "Ground-Target Quick Cast",
                DropdownId::QuickCastGround,
                true,
            );
        });
    });
    section_card(parent, ctx, "Display", |card| {
        control_row(card, ctx, |r| {
            draw_dropdown(
                r,
                ctx,
                snap,
                "Action Bar Layout",
                DropdownId::ActionBarStyle,
                true,
            );
            draw_slider(
                r,
                ctx,
                snap,
                "Reticle Opacity",
                SliderId::ActionReticleOpacity,
                true,
            );
        });
        described_checkboxes(
            card,
            ctx,
            snap,
            &[
                (
                    "Always Show Crosshair",
                    BoolId::ActionCrosshairAlways,
                    true,
                    "The crosshair also shows while you are not fighting. It still hides while the mouse cursor is free or the ability wheel is open.",
                ),
                (
                    "Key Over What You Can Use",
                    BoolId::ActionInteractPrompt,
                    true,
                    "In the action camera, the Interact key shows over the character, corpse or object that it would use.",
                ),
            ],
        );
        checkbox_grid(
            card,
            ctx,
            snap,
            &[
                ("Minimal Action HUD", BoolId::ActionMinimalHud, true),
                ("Top Compass Bar", BoolId::ActionTopCompass, true),
            ],
        );
    });
}

fn build_lightsaber_page(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
) {
    let dismember_on = snap.gameplay.graphics.dismemberment;

    section_card(parent, ctx, "Lightsabers & Blasters", |card| {
        checkbox_grid(
            card,
            ctx,
            snap,
            &[
                ("Lightsaber Marks", BoolId::SaberMarks, true),
                ("Blaster Marks", BoolId::BlasterMarks, true),
                ("Lightsaber Smear", BoolId::SaberSmear, true),
                ("Rounded Lightsaber Blades", BoolId::RoundSabers, true),
            ],
        );
        described_checkboxes(
            card,
            ctx,
            snap,
            &[
                (
                    "Blaster Hit Jolts",
                    BoolId::BoltJolts,
                    true,
                    "A blaster bolt that hits a character jolts the part of the body it strikes. This changes only how the hit looks.",
                ),
                (
                    "Rounded Blaster Bolts",
                    BoolId::RoundBolts,
                    true,
                    "A blaster bolt is drawn as a round beam. Without this option it is a flat strip, which can show when a bolt is seen from the front or from close by.",
                ),
            ],
        );
    });
    section_card(parent, ctx, "Dismemberment", |card| {
        checkbox_grid(
            card,
            ctx,
            snap,
            &[
                ("Dismemberment", BoolId::Dismemberment, true),
                ("Decapitations", BoolId::Decapitation, dismember_on),
                ("Animated Deaths", BoolId::AnimatedDeaths, dismember_on),
            ],
        );
        control_row(card, ctx, |r| {
            draw_slider(
                r,
                ctx,
                snap,
                "Dismemberment Rate",
                SliderId::DismembermentRate,
                dismember_on,
            );
        });
    });
}

/// The effects that OpenHero adds to the look of SWTOR's world and characters.
/// Two of the switches they need, Ground Clutter and Hair & Cloth Physics, are
/// SWTOR's own and stay on the Graphics page.
fn build_visual_effects_page(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
) {
    let clutter_on = snap.gameplay.graphics.ground_clutter;
    let cloth_on = snap.gameplay.cloth_physics;

    section_card(parent, ctx, "World", |card| {
        described_checkboxes(
            card,
            ctx,
            snap,
            &[
                (
                    "Bending Grass",
                    BoolId::BendingGrass,
                    clutter_on,
                    "Terrain grass leans away from characters near it and straightens after they pass. It needs Ground Clutter, which is on the Graphics page of the Game tab. SWTOR does not have this effect.",
                ),
                (
                    "Cuttable Grass",
                    BoolId::CuttableGrass,
                    clutter_on,
                    "Lightsaber swings cut terrain grass, and the clippings fly off. The grass grows back after about a minute. Bushes and flowers that are separate models stay whole. It needs Ground Clutter, which is on the Graphics page of the Game tab. SWTOR does not have this effect.",
                ),
                (
                    "Shoreline Foam",
                    BoolId::ShorelineFoam,
                    true,
                    "A thin, pale line of foam follows the edge of the water along land, objects and characters. Lava and water that never moves have no foam. It costs more at the lowest shadow quality. SWTOR does not have this effect.",
                ),
            ],
        );
        checkbox_grid(
            card,
            ctx,
            snap,
            &[
                ("Hide Open Phase Walls", BoolId::HideOpenPhaseWalls, true),
                ("Show Loot Beams", BoolId::LootBeams, true),
            ],
        );
    });
    section_card(parent, ctx, "Effect Lights", |card| {
        described_checkboxes(
            card,
            ctx,
            snap,
            &[
                (
                    "More Effect Lights",
                    BoolId::MoreEffectLights,
                    true,
                    "Up to 24 effect lights, such as those of lightsabers and explosions, light their surroundings at once. While this is off, the limit is 10. SWTOR does not have this option.",
                ),
                (
                    "Blaster Bolt Lights",
                    BoolId::BoltLights,
                    true,
                    "Each visible blaster bolt carries a small light in its own color. Bolt lights count towards the limit on effect lights, and the lights of lightsabers and abilities go first. SWTOR does not have this effect.",
                ),
            ],
        );
    });
    section_card(parent, ctx, "Characters", |card| {
        checkbox_grid(
            card,
            ctx,
            snap,
            &[
                ("NPC Cloth Physics", BoolId::NpcCloth, cloth_on),
                (
                    "Conversation Cloth Physics",
                    BoolId::ConversationCloth,
                    cloth_on,
                ),
            ],
        );
        note(
            card,
            ctx,
            "The two cloth settings need Hair & Cloth Physics, which is on the Graphics page of the Game tab.",
        );
        control_row(card, ctx, |r| {
            draw_dropdown(
                r,
                ctx,
                snap,
                "Skin Normal Strength",
                DropdownId::SkinNormalStrength,
                true,
            );
        });
    });
}

fn build_interface_page(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
) {
    section_card(parent, ctx, "HUD Layout by Combat Style", |card| {
        note(
            card,
            ctx,
            "Each combat style can have a HUD layout profile of its own. OpenHero changes to it when you change the combat style. You make your own profiles in the Interface Editor. A profile that you save or load there also becomes the profile of the combat style you are playing, if that style has its own profile or is Tactical. A style whose profile is missing uses its default until the profile is back.",
        );
        control_row(card, ctx, |r| {
            for (label, style) in [
                ("Classic HUD Layout", CombatStyle::Classic),
                ("Action HUD Layout", CombatStyle::Action),
                ("Tactical HUD Layout", CombatStyle::Tactical),
            ] {
                draw_dropdown(r, ctx, snap, label, DropdownId::StyleProfile(style), true);
            }
        });
    });
    section_card(parent, ctx, "Conversation Subtitles", |card| {
        checkbox_grid(
            card,
            ctx,
            snap,
            &[("Show Subtitles Above Wheel", BoolId::SubtitlesAbove, true)],
        );
        control_row(card, ctx, |r| {
            draw_slider(
                r,
                ctx,
                snap,
                "Subtitle Text Scale",
                SliderId::SubtitleScale,
                true,
            );
            draw_dropdown(
                r,
                ctx,
                snap,
                "Speaker Name Colour",
                DropdownId::SpeakerColour,
                true,
            );
            draw_slider(
                r,
                ctx,
                snap,
                "Subtitle Backing Opacity",
                SliderId::SubtitleBackground,
                true,
            );
        });
    });
}

fn build_gamepad_page(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
) {
    section_card(parent, ctx, "Sticks", |card| {
        control_row(card, ctx, |r| {
            draw_slider(
                r,
                ctx,
                snap,
                "Gamepad Look Speed",
                SliderId::StickSpeed,
                true,
            );
            draw_slider(r, ctx, snap, "Gamepad Dead Zone", SliderId::DeadZone, true);
        });
    });
    build_gamepad_menus(parent, ctx, snap);
}

/// A control in a column of its own, with its description `gap` under it.
fn described(
    grid: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    gap: f32,
    text: &str,
    control: impl FnOnce(&mut ChildSpawnerCommands),
) {
    grid.spawn(Node {
        width: Val::Percent(100.0),
        min_width: Val::Px(0.0),
        flex_direction: FlexDirection::Column,
        row_gap: ctx.px(gap),
        flex_shrink: 0.0,
        ..default()
    })
    .with_children(|cell| {
        control(cell);
        hint(cell, ctx, text);
    });
}

/// How menus and windows work with a gamepad.
fn build_gamepad_menus(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
) {
    section_card(parent, ctx, "Menus on a Gamepad", |card| {
        described_checkboxes(
            card,
            ctx,
            snap,
            &[
                (
                    "Use Windows With the Gamepad",
                    BoolId::MenuFocus,
                    true,
                    "The gamepad moves a marker from button to button in the open window. While this is off, the gamepad keeps controlling your character when a window opens, and the ring of windows does not open. The Escape menu, Preferences, the defeat window, character select and the character creator always work with a gamepad, so you can turn this on again.",
                ),
                (
                    "Swap A and B",
                    BoolId::MenuSwapAAndB,
                    true,
                    "In menus, the B button selects and the A button goes back. On a PlayStation gamepad, the Circle button selects and the Cross button goes back. The buttons keep their use in combat.",
                ),
            ],
        );
    });
    section_card(parent, ctx, "Ring of Windows", |card| {
        let accept = symbols::role_name(Role::Accept);
        // The player can choose the button, and each combat style has its own
        // default.
        let hold = match snap.pad_profile.ring_buttons().first() {
            Some(ring) if ring.when == Modifiers::NONE => {
                let button = symbols::source_name(&Source::Pad(ring.button));
                format!("Hold the {button} button")
            }
            Some(_) => "Hold the buttons you chose for the Window Ring".to_string(),
            None => "Choose a button for the Window Ring under Key Bindings. Hold it".to_string(),
        };
        described(
            card,
            ctx,
            LABEL_GAP,
            &format!(
                "{hold}, and a ring with eight windows opens. Point at a window with the D-pad or the right stick. With Stay Open, the ring stays on the screen if you let go of the button without pointing at a window. You then press {accept} to open one. With Hold and Release, the ring always closes when you let go of the button. It opens the window you point at, or no window if you went back to the middle."
            ),
            |cell| {
                draw_dropdown(
                    cell,
                    ctx,
                    snap,
                    "Window Ring",
                    DropdownId::MenuWindowRing,
                    true,
                );
            },
        );
    });
    section_card(parent, ctx, "Held Buttons", |card| {
        described(
            card,
            ctx,
            LABEL_GAP,
            "This is how long you hold a gamepad button until its hold starts, such as the ability wheel or the ring of windows. A shorter press counts as a tap.",
            |cell| {
                draw_slider(
                    cell,
                    ctx,
                    snap,
                    "Button Hold Time",
                    SliderId::ButtonHoldTime,
                    true,
                );
            },
        );
    });
    section_card(parent, ctx, "D-pad and Pointer", |card| {
        control_row(card, ctx, |r| {
            for (label, id, text) in [
                (
                    "Repeat Delay",
                    SliderId::MenuRepeatDelay,
                    "This is how long you hold the D-pad before the marker starts to move by itself.",
                ),
                (
                    "Repeat Speed",
                    SliderId::MenuRepeatSpeed,
                    "This is how many steps the marker moves in a second while you hold the D-pad.",
                ),
                (
                    "Free Pointer Speed",
                    SliderId::MenuPointerSpeed,
                    "Click the right stick in a window to move a pointer with that stick. At 100%, the pointer crosses the height of the screen in one second.",
                ),
            ] {
                described(r, ctx, LABEL_GAP, text, |cell| {
                    draw_slider(cell, ctx, snap, label, id, true);
                });
            }
        });
    });
    section_card(parent, ctx, "Button Hints", |card| {
        control_row(card, ctx, |r| {
            described(
                r,
                ctx,
                LABEL_GAP,
                "This sets which gamepad's button symbols the game shows. Automatic shows the symbols of the gamepad you used last.",
                |cell| {
                    draw_dropdown(
                        cell,
                        ctx,
                        snap,
                        "Button Symbols",
                        DropdownId::MenuSymbols,
                        true,
                    );
                },
            );
            described(
                r,
                ctx,
                CHECK_HINT_GAP,
                "A bar at the bottom of the screen shows what each button does in the open window. You see it only while you use a gamepad.",
                |cell| {
                    let on = get_bool(snap, &BoolId::MenuHintBar);
                    draw_checkbox(cell, ctx, "Show Hint Bar", on, BoolId::MenuHintBar, true);
                },
            );
            described(
                r,
                ctx,
                CHECK_HINT_GAP,
                "The hint bar also shows the gamepad buttons for choosing a reply, skipping a line and leaving a conversation. This option needs Show Hint Bar.",
                |cell| {
                    let id = BoolId::ConversationHints;
                    let on = get_bool(snap, &id);
                    let usable = get_bool(snap, &BoolId::MenuHintBar);
                    draw_checkbox(cell, ctx, "Show Hints in Conversations", on, id, usable);
                },
            );
        });
    });
}

fn build_sound_page(parent: &mut ChildSpawnerCommands, ctx: &DrawCtx) {
    section_card(parent, ctx, "Sound (Unimplemented)", |card| {
        note(
            card,
            ctx,
            "Persisted audio volume controls are not yet wired to a user sound settings backend.",
        );
        control_row(card, ctx, |r| {
            draw_dimmed_stub(r, ctx, "Enable Sound", "Not Implemented");
            draw_dimmed_stub(r, ctx, "Master Volume", "Not Implemented");
            draw_dimmed_stub(r, ctx, "Music Volume", "Not Implemented");
            draw_dimmed_stub(r, ctx, "Sound Effects Volume", "Not Implemented");
            draw_dimmed_stub(r, ctx, "Voice Volume", "Not Implemented");
            draw_dimmed_stub(r, ctx, "Ambient Volume", "Not Implemented");
            draw_dimmed_stub(r, ctx, "Background Audio", "Not Implemented");
        });
    });
}

fn build_social_page(parent: &mut ChildSpawnerCommands, ctx: &DrawCtx) {
    section_card(parent, ctx, "Social & Chat (Unimplemented)", |card| {
        control_row(card, ctx, |r| {
            draw_dimmed_stub(r, ctx, "Auto-Decline Guild Invites", "Not Implemented");
            draw_dimmed_stub(r, ctx, "Auto-Decline Trade Requests", "Not Implemented");
            draw_dimmed_stub(r, ctx, "Enable Profanity Filter", "Not Implemented");
            draw_dimmed_stub(r, ctx, "Show Chat Timestamps", "Not Implemented");
        });
    });
}

fn build_testing_page(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
) {
    let played = !ctx.state.draft.as_ref().is_some_and(|d| d.at_select);
    section_card(parent, ctx, "Character & Simulation", |card| {
        if !played {
            note(
                card,
                ctx,
                "The dimmed options and tools on this page need a character in the world. Play a character to use them.",
            );
        }
        control_row(card, ctx, |r| {
            draw_dropdown(r, ctx, snap, "Class Loadout", DropdownId::Loadout, played);
            draw_dropdown(r, ctx, snap, "Discipline", DropdownId::Discipline, played);
            draw_dropdown(
                r,
                ctx,
                snap,
                "Player Model",
                DropdownId::PlayerModel,
                played,
            );
            draw_dropdown(
                r,
                ctx,
                snap,
                "Simulated Population",
                DropdownId::SimPop,
                true,
            );
        });
        checkbox_grid(
            card,
            ctx,
            snap,
            &[
                ("God Mode", BoolId::GodMode, played),
                ("Autoplay AI", BoolId::Autoplay, played),
                ("Unlock All Appearances", BoolId::UnlockAllAppearances, true),
            ],
        );
    });

    section_card(parent, ctx, "Actions & Scenes (Immediate)", |card| {
        action_grid(card, ctx, 3, |r| {
            spawn_action_btn(
                r,
                ctx,
                "Open Character Creator",
                Part::ButtonPlain,
                TestingAction::CharacterCreator,
            );
            spawn_action_btn(
                r,
                ctx,
                "Spawn Enemy",
                Part::ButtonPlain,
                TestingAction::SpawnEnemy,
            );
            spawn_action_btn(
                r,
                ctx,
                "Remove All Enemies",
                Part::ButtonPlain,
                TestingAction::RemoveEnemies,
            );
            spawn_action_btn(
                r,
                ctx,
                "Select Map",
                Part::ButtonPlain,
                TestingAction::MapPicker,
            );
            spawn_action_btn(
                r,
                ctx,
                "Bounty Hunter Ship (Restart)",
                Part::ButtonPlain,
                TestingAction::TestArea,
            );
            spawn_action_btn(
                r,
                ctx,
                "Grant Starter Companion",
                Part::ButtonPlain,
                TestingAction::GrantStarterCompanion,
            );
            spawn_action_btn(
                r,
                ctx,
                "Reset Controls to Defaults",
                Part::ButtonRed,
                TestingAction::ResetControls,
            );
            spawn_action_btn(
                r,
                ctx,
                "Restart Esseles",
                Part::ButtonPlain,
                TestingAction::RestartEsseles,
            );
            spawn_action_btn(
                r,
                ctx,
                "Restart Black Talon",
                Part::ButtonPlain,
                TestingAction::RestartBlackTalon,
            );
            spawn_action_btn(
                r,
                ctx,
                "Restart Assault on Tython",
                Part::ButtonPlain,
                TestingAction::RestartTython,
            );
            spawn_action_btn(
                r,
                ctx,
                "Start Fallen Empire (Level 60)",
                Part::ButtonPlain,
                TestingAction::StartFallenEmpire,
            );
            spawn_action_btn(
                r,
                ctx,
                "Wipe Flashpoint Progress",
                Part::ButtonRed,
                TestingAction::WipeFlashpoints,
            );
            spawn_action_btn(
                r,
                ctx,
                "Report Issue on GitHub",
                Part::ButtonPlain,
                TestingAction::ReportIssue,
            );
        });
    });

    section_card(parent, ctx, "Class Story Test (Restart)", |card| {
        action_grid(card, ctx, 4, |r| {
            for (_, class_name) in input::options::loadouts() {
                spawn_action_btn(
                    r,
                    ctx,
                    class_name,
                    Part::ButtonPlain,
                    TestingAction::StoryClass(class_name),
                );
            }
        });
    });
}

fn spawn_action_btn(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    label: &str,
    part: Part,
    action: TestingAction,
) {
    let at_select = ctx.state.draft.as_ref().is_some_and(|d| d.at_select);
    let enabled = !(at_select && action.needs_character());
    spawn_btn(
        parent,
        ctx,
        label,
        part,
        PrefAction::Testing(action),
        enabled,
    );
}

/// A button as wide as its cell. `part` is one of the `Button` parts. A long
/// text breaks into lines.
fn spawn_btn(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    label: &str,
    part: Part,
    action: PrefAction,
    enabled: bool,
) {
    let mut btn = widgets::button(
        parent,
        &ctx.style,
        Node {
            width: Val::Percent(100.0),
            min_width: Val::Px(0.0),
            min_height: ctx.px(part.natural_size().y),
            padding: UiRect::axes(ctx.px(8.0), ctx.px(5.0)),
            flex_shrink: 0.0,
            ..default()
        },
        part,
        "",
        control_state(false, enabled),
    );
    btn.with_child((
        ctx.text(&label.to_uppercase(), SIZE_BODY, text_colour(enabled)),
        LetterSpacing::Px(0.8 * ctx.style.scale),
        TextLayout::justify(Justify::Center),
        RetailLabel,
    ));
    if enabled {
        btn.insert((page_target(TargetId::of("tool", label)), action));
    }
}

/// A square button with a glyph. Its rim and its glyph shrink with it.
fn spawn_glyph_btn(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    side: f32,
    glyph: &'static str,
    action: PrefAction,
    target: MenuTarget,
) {
    let small = side / Part::ButtonIcon.natural_size().x;
    let style = Style {
        scale: ctx.style.scale * small,
        ..ctx.style.clone()
    };
    widgets::icon_button(
        parent,
        &style,
        Node {
            width: ctx.px(side),
            height: ctx.px(side),
            flex_shrink: 0.0,
            ..default()
        },
        glyph,
        RetailControl::default(),
    )
    .insert((action, target));
}

fn build_keybinds_page(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
    cat: KeyBindCategory,
) {
    // Profile switcher + hint bar.
    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: ctx.px(LABEL_GAP),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|bar| {
            bar.spawn(Node {
                flex_direction: FlexDirection::Row,
                column_gap: ctx.px(24.0),
                ..default()
            })
            .with_children(|choices| {
                for kind in KeyBindProfileKind::ALL {
                    widgets::radio(
                        choices,
                        &ctx.style,
                        Node {
                            height: ctx.px(ROW),
                            flex_shrink: 0.0,
                            ..default()
                        },
                        kind.label(),
                        RetailControl::selected(ctx.state.kb_profile == kind),
                    )
                    .insert((
                        page_target(TargetId::of("profile", kind.label())).click("Show bindings"),
                        PrefAction::SelectKeyBindProfile(kind),
                    ));
                }
            });

            let start = symbols::source_name(&Source::Pad(PadButton::Start));
            let holds = match ctx.state.kb_profile {
                KeyBindProfileKind::Gamepad => {
                    " Hold the button longer to choose between a hold and a press."
                }
                KeyBindProfileKind::KeyboardMouse => "",
            };
            note(
                bar,
                ctx,
                &format!(
                    "Click Key 1 or Key 2 to bind. Press Escape, or {start} on a gamepad, to cancel. \
                     If another action uses the new key, the two actions swap their keys.{holds}",
                ),
            );
        });

    let profile = match ctx.state.kb_profile {
        KeyBindProfileKind::KeyboardMouse => &snap.kb_profile,
        KeyBindProfileKind::Gamepad => &snap.pad_profile,
    };

    for (idx, row_def) in keybind_rows(cat).iter().enumerate() {
        if idx > 0 {
            widgets::divider(
                parent,
                &ctx.style,
                Node {
                    width: Val::Percent(100.0),
                    height: ctx.px(1.0),
                    flex_shrink: 0.0,
                    ..default()
                },
                Part::DividerRow,
            );
        }
        let action = row_def.action_for(ctx.state.kb_profile, snap.style);
        let slots = action_slots(profile, action);
        parent
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Start,
                column_gap: ctx.px(GAP),
                flex_shrink: 0.0,
                ..default()
            })
            .with_children(|row| {
                // The two keys stand below each other, as in SWTOR.
                row.spawn(Node {
                    width: ctx.px(355.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: ctx.px(5.0),
                    flex_shrink: 0.0,
                    ..default()
                })
                .with_children(|keys| {
                    for (slot, binding) in slots.iter().enumerate() {
                        let capturing = ctx.state.capturing().is_some_and(|c| {
                            c.profile == ctx.state.kb_profile
                                && c.action == action
                                && c.slot == slot
                        });
                        let (label, colour) = match binding {
                            _ if capturing => ("PRESS KEY...".to_string(), HEADING),
                            Some(binding) => (format_binding(binding).to_uppercase(), TEXT),
                            None => ("NOT BOUND".to_string(), CANNOT_PAY),
                        };
                        keys.spawn(Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: ctx.px(GAP),
                            ..default()
                        })
                        .with_children(|key| {
                            key.spawn((
                                ctx.text(&format!("Key {}:", slot + 1), SIZE_BODY, HEADING),
                                Node {
                                    width: ctx.px(62.0),
                                    flex_shrink: 0.0,
                                    ..default()
                                },
                            ));
                            // The text has a colour of its own, so it is no
                            // label of the button.
                            widgets::button(
                                key,
                                &ctx.style,
                                Node {
                                    // Most keys fit, so the buttons that
                                    // clear them stand below each other.
                                    min_width: ctx.px(180.0),
                                    height: ctx.px(BUTTON),
                                    padding: UiRect::horizontal(ctx.px(9.0)),
                                    flex_shrink: 0.0,
                                    ..default()
                                },
                                Part::ButtonPlain,
                                "",
                                RetailControl::selected(capturing),
                            )
                            .insert((
                                page_target(TargetId::of(
                                    "bind",
                                    format!("{}/{slot}", row_def.label),
                                ))
                                .click("Bind"),
                                PrefAction::BeginKeyBindCapture { action, slot },
                            ))
                            .with_child((
                                ctx.text(&label, SIZE_BODY, colour),
                                LetterSpacing::Px(0.8 * ctx.style.scale),
                                TextLayout::no_wrap(),
                            ));

                            if binding.is_some() {
                                let id =
                                    TargetId::of("unbind", format!("{}/{slot}", row_def.label));
                                spawn_glyph_btn(
                                    key,
                                    ctx,
                                    BUTTON,
                                    "x",
                                    PrefAction::ClearKeyBindSlot { action, slot },
                                    page_target(id).click("Clear binding"),
                                );
                            }
                        });
                    }
                });

                row.spawn((
                    ctx.text(row_def.label, SIZE_BODY, TEXT),
                    Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        min_width: Val::Px(0.0),
                        margin: UiRect::top(ctx.px(2.0)),
                        ..default()
                    },
                ));

                spawn_glyph_btn(
                    row,
                    ctx,
                    BUTTON,
                    "reset",
                    PrefAction::ResetKeyBindRow(action),
                    page_target(TargetId::of("reset", row_def.label)).click("Reset binding"),
                );
            });
    }
}

fn build_custom_page(
    parent: &mut ChildSpawnerCommands,
    ctx: &DrawCtx,
    snap: &PreferencesSnapshot,
    tab: &str,
    page: &str,
) {
    let Some(cp) = snap
        .custom_pages
        .iter()
        .find(|p| p.tab == tab && p.page == page)
    else {
        note(
            parent,
            ctx,
            "No custom options are registered for this page.",
        );
        return;
    };

    section_card(parent, ctx, &format!("{} — {}", cp.tab, cp.page), |card| {
        for opt in &cp.options {
            let kind = snap.custom_values.get(&opt.id).unwrap_or(&opt.kind);
            let control = |cell: &mut ChildSpawnerCommands| match kind {
                OptionControlKind::Bool { .. } => {
                    draw_checkbox(
                        cell,
                        ctx,
                        &opt.name,
                        get_bool(snap, &BoolId::Custom(opt.id.clone())),
                        BoolId::Custom(opt.id.clone()),
                        true,
                    );
                }
                OptionControlKind::Float { .. } => {
                    draw_slider(
                        cell,
                        ctx,
                        snap,
                        &opt.name,
                        SliderId::Custom(opt.id.clone()),
                        true,
                    );
                }
                OptionControlKind::Enum { .. } => {
                    draw_dropdown(
                        cell,
                        ctx,
                        snap,
                        &opt.name,
                        DropdownId::Custom(opt.id.clone()),
                        true,
                    );
                }
            };
            let gap = match kind {
                OptionControlKind::Bool { .. } => CHECK_HINT_GAP,
                _ => LABEL_GAP,
            };
            if opt.tip.trim().is_empty() {
                control(card);
            } else {
                described(card, ctx, gap, &opt.tip, control);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::super::window_frame::pad_tests::{assert_all_reached, laid_out};
    use super::super::model::{KeyBindCapture, PreferencesDraft, start_cancels};
    use super::super::{above, focus_after_turn, neighbour};
    use super::*;
    use crate::addon_runtime::AddonView;
    use crate::menu_focus::Reported;
    use tor_vfs::package::{AddonFormat, Affects};

    fn addon(id: &str, enabled: bool) -> AddonView {
        AddonView {
            id: id.to_string(),
            name: format!("Addon {id}"),
            version: "1".to_string(),
            author: "Nobody".to_string(),
            description: "It does nothing.".to_string(),
            format: AddonFormat::OpenHero,
            affects: Affects::Cosmetic,
            enabled,
            live_reloadable: true,
            requires_restart: false,
            restart_required_pending: false,
            file_count: 1,
            node_override_count: 0,
            wem_override_count: 0,
            notices: Vec::new(),
        }
    }

    /// Runs a test with a fresh draft and a settings folder of its own.
    fn with_state(test: impl FnOnce(&mut PreferencesState)) {
        let _guard = crate::flash::LIVE_STATE_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let name = format!("openhero_prefs_pad_{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::create_dir_all(&dir);
        let before = std::env::var_os("OPENHERO_SETTINGS");
        unsafe { std::env::set_var("OPENHERO_SETTINGS", &dir) };
        let mut state = PreferencesState {
            draft: Some(PreferencesDraft::capture(
                &crate::config::new_game(false),
                &Default::default(),
                None,
            )),
            ..default()
        };
        test(&mut state);
        match before {
            Some(v) => unsafe { std::env::set_var("OPENHERO_SETTINGS", v) },
            None => unsafe { std::env::remove_var("OPENHERO_SETTINGS") },
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The window's inside at its design size.
    fn drawn(state: &PreferencesState) -> Vec<Reported> {
        let catalog = AddonCatalog {
            entries: vec![addon("a", true), addon("b", false), addon("c", true)],
            ..default()
        };
        let size = super::super::DESIGN_BODY;
        laid_out(size.as_uvec2(), |commands| {
            let root = spawn_root(commands);
            commands.entity(root).insert(Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: root_padding(1.0),
                overflow: Overflow::clip(),
                ..default()
            });
            let menubar = MenubarConfig::default();
            rebuild(
                commands,
                root,
                state,
                Some(&catalog),
                &menubar,
                None,
                None,
                1.0,
                1.0,
            );
        })
    }

    /// The window in a frame of this size.
    fn app(state: &PreferencesState, width: Val, height: Val) -> App {
        use super::super::super::window_frame::pad_tests::drawn;
        drawn(super::super::DESIGN_BODY.as_uvec2(), |commands| {
            let root = spawn_root(commands);
            commands.entity(root).insert(Node {
                position_type: PositionType::Absolute,
                width,
                height,
                flex_direction: FlexDirection::Column,
                ..default()
            });
            let menubar = MenubarConfig::default();
            rebuild(commands, root, state, None, &menubar, None, None, 1.0, 1.0);
        })
    }

    #[test]
    fn every_text_has_a_width() {
        with_state(|state| {
            for tab in PrefsTab::ALL {
                let pages = &state.draft.as_ref().unwrap().draft.custom_pages;
                for item in sidebar_items(tab, pages) {
                    (state.tab, state.sidebar) = (tab, item.clone());
                    let mut app = app(state, Val::Percent(100.0), Val::Percent(100.0));
                    let world = app.world_mut();
                    for (text, node) in world.query::<(&Text, &ComputedNode)>().iter(world) {
                        let shown = text.is_empty() || node.size().x > 0.0;
                        assert!(shown, "{item:?}: {:?} has no width", text.0);
                    }
                }
            }
        });
    }

    #[test]
    fn a_window_without_a_size_does_not_stop_the_game() {
        with_state(|state| {
            for tab in PrefsTab::ALL {
                let pages = &state.draft.as_ref().unwrap().draft.custom_pages;
                for item in sidebar_items(tab, pages) {
                    (state.tab, state.sidebar) = (tab, item);
                    app(state, Val::Px(0.0), Val::Px(0.0));
                }
            }
        });
    }

    #[test]
    fn the_dpad_reaches_every_part_of_every_page() {
        with_state(|state| {
            for tab in PrefsTab::ALL {
                let pages = &state.draft.as_ref().unwrap().draft.custom_pages;
                for item in sidebar_items(tab, pages) {
                    for kind in KeyBindProfileKind::ALL {
                        let binds = matches!(item, SidebarItem::KeyBind(_));
                        if !binds && kind != KeyBindProfileKind::ALL[0] {
                            continue;
                        }
                        (state.tab, state.sidebar) = (tab, item.clone());
                        state.kb_profile = kind;
                        let name = format!("{item:?} {kind:?}");
                        let parts = drawn(state);
                        let start = assert_all_reached(&name, PREFERENCES_ID, &parts);
                        assert_eq!(start, Some(sidebar_target_id(&item)), "{name}");
                    }
                }
            }
        });
    }

    #[test]
    fn an_open_list_and_the_question_are_windows_of_their_own() {
        with_state(|state| {
            state.open_dropdown = Some(DropdownId::WindowMode);
            let window = above(state).unwrap();
            let parts = drawn(state);
            let start = assert_all_reached("the list", window.id.as_str(), &parts).unwrap();
            let snap = &state.draft.as_ref().unwrap().draft;
            let (chosen, _) = dropdown_options(snap, &DropdownId::WindowMode, None);
            assert_eq!(start, TargetId::of("choices", chosen));

            state.open_dropdown = None;
            state.confirm_default = true;
            let window = above(state).unwrap();
            assert!(window.keeps_pad);
            let parts = drawn(state);
            let start = assert_all_reached("the question", window.id.as_str(), &parts);
            // The safe answer.
            assert_eq!(start, Some(TargetId::of("answers", "no")));

            state.confirm_default = false;
            let press = |button| Binding {
                source: Source::Pad(button),
                when: input::Modifiers::NONE,
            };
            // An attack starts with the press of its button, so there is no
            // room for a hold.
            let pad = &mut state.draft.as_mut().unwrap().draft.pad_profile;
            let attacks = press(PadButton::RightTrigger);
            pad.binds.insert(attacks, input::Action::Attack);
            for (button, first) in [
                (PadButton::RightStick, "hold"),
                (PadButton::RightTrigger, "press"),
            ] {
                state.capture = Some(KeyBindCapture {
                    profile: KeyBindProfileKind::Gamepad,
                    action: input::Action::AbilityWheel,
                    slot: 0,
                    held: Some(press(button)),
                });
                assert!(state.waits_for_binding().is_none());
                let window = above(state).unwrap();
                assert!(window.keeps_pad);
                let parts = drawn(state);
                let start = assert_all_reached("the hold", window.id.as_str(), &parts);
                assert_eq!(start, Some(TargetId::of("answers", first)));
            }
            state.capture = None;
            assert!(above(state).is_none());
        });
    }

    #[test]
    fn start_leaves_a_capture_except_on_the_row_it_belongs_to() {
        use KeyBindProfileKind::{Gamepad, KeyboardMouse};
        for (profile, action, cancels) in [
            (Gamepad, input::Action::Jump, true),
            (Gamepad, input::Action::Menu, false),
            (Gamepad, input::Action::WindowRing, false),
            (KeyboardMouse, input::Action::Jump, true),
            (KeyboardMouse, input::Action::Menu, true),
            (KeyboardMouse, input::Action::WindowRing, true),
        ] {
            let capture = KeyBindCapture {
                profile,
                action,
                slot: 0,
                held: None,
            };
            assert_eq!(start_cancels(&capture), cancels, "{profile:?} {action:?}");
        }
    }

    #[test]
    fn the_bumpers_stop_at_the_ends_and_keep_the_focus_in_its_part() {
        let tabs = PrefsTab::ALL;
        assert_eq!(neighbour(&tabs, &tabs[0], 1), Some(tabs[1]));
        assert_eq!(neighbour(&tabs, &tabs[0], -1), None);
        assert_eq!(neighbour(&tabs, &tabs[2], 1), None);
        let page = SidebarItem::Game(GameCategory::Sound);
        let after = |id: &TargetId| focus_after_turn(id.as_str(), tabs[0], &page);
        let old = sidebar_target_id(&SidebarItem::Game(GameCategory::Graphics));
        assert_eq!(after(&old), Some(sidebar_target_id(&page)));
        assert_eq!(after(&tab_target_id(tabs[1])), Some(tab_target_id(tabs[0])));
        assert_eq!(after(&TargetId::of("switch", "Bloom")), None);
    }

    #[test]
    fn a_slider_has_a_mark_for_each_step_up_to_twenty() {
        assert_eq!(tick_count(1.0, 4.0, 1.0), 3);
        assert_eq!(tick_count(0.0, 20.0, 1.0), 20);
        assert_eq!(tick_count(0.0, 100.0, 1.0), 20);
        assert_eq!(tick_count(0.0, 1.0, 0.0), 20);
        assert_eq!(tick_count(1.0, 1.0, 1.0), 20);
    }

    /// The frame's lower edge lies over the bottom of the window's inside. The
    /// tabs, the footer and the two panels stay above it at every size.
    #[test]
    fn the_tabs_stay_above_the_frames_edge_at_every_size() {
        with_state(|state| {
            for scale in [0.5, 1.0, 2.0] {
                let size = super::super::DESIGN_BODY * scale;
                let parts = laid_out(size.as_uvec2(), |commands| {
                    let root = spawn_root(commands);
                    commands.entity(root).insert(Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        padding: root_padding(scale),
                        ..default()
                    });
                    let menubar = MenubarConfig::default();
                    rebuild(
                        commands, root, state, None, &menubar, None, None, scale, 1.0,
                    );
                });
                let bottom = |list: &str| {
                    let mine = |p: &&Reported| p.target.list.as_deref() == Some(list);
                    let parts = parts.iter().filter(mine);
                    parts.map(|p| p.rect.max.y).fold(0.0, f32::max)
                };
                let (footer, tabs) = (bottom(FOOTER), bottom("tabs"));
                assert!(footer > 0.0 && footer < tabs, "{scale}: {footer} {tabs}");
                assert!(
                    tabs <= size.y - FRAME_EDGE - 8.0 * scale + 1.0,
                    "{scale}: {tabs}"
                );
            }
        });
    }

    /// The page's scroll area reaches almost to the panel's lower edge. The two
    /// drawings of the panel meet, and together they cover it.
    #[test]
    fn the_page_takes_the_room_of_the_second_box() {
        type Place = (&'static ComputedNode, &'static UiGlobalTransform);
        let edge = |(node, at): (&ComputedNode, &UiGlobalTransform)| {
            Rect::from_center_size(at.translation, node.size())
        };
        with_state(|state| {
            for height in [100.0, 50.0] {
                let mut app = app(state, Val::Percent(100.0), Val::Percent(height));
                let world = app.world_mut();
                let mut pages = world.query_filtered::<Place, With<PrefsContentScroll>>();
                let page = edge(pages.single(world).unwrap());
                let mut panels = world.query::<(&PrefsPanel, Place, &Children)>();
                let mut panels = panels.iter(world);
                let (_, panel, children) = panels.find(|p| p.0.0 == Pane::Page).unwrap();
                let panel = edge(panel);
                assert!((panel.max.y - page.max.y - 22.0).abs() <= 1.0);
                let [upper, lower] = [0, 1].map(|at| {
                    let piece = world.entity(children[at]);
                    assert_eq!(piece.get::<Node>().unwrap().overflow, Overflow::clip());
                    let node = piece.get::<ComputedNode>().unwrap();
                    edge((node, piece.get::<UiGlobalTransform>().unwrap()))
                });
                assert!((upper.max.y - lower.min.y).abs() <= 1.0);
                assert!(upper.min.y <= panel.min.y && lower.max.y >= panel.max.y);
                assert!(upper.min.x <= panel.min.x && upper.max.x >= panel.max.x);
            }
        });
    }
}
