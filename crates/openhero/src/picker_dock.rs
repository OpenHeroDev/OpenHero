//! Docked Bevy UI for the map-selection (`Picker`) and NPC-spawner
//! (`EnemyPicker`) testing menus inside custom Flash `DockedPanel` shells.

use std::hash::{Hash, Hasher};

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
#[cfg(test)]
use bevy::ui::UiGlobalTransform;
use bevy::window::PrimaryWindow;
use viewer::chooser::{Picker, ROWS};

use crate::flash::custom_menus::even_inside;
use crate::flash::retail_ui::{
    HEADING, Look, Part, PointerState, RetailControl, Style, TEXT, VALUE, widgets,
};
use crate::flash::window_frame::{FrameMenus, RustWindowFrames, steady};
use crate::flash::{GameUiFont, Overlay, docks, ui_theme};
use crate::menu_focus::{
    Axis, MenuAct, MenuHand, MenuList, MenuPress, MenuScroll, MenuTarget, ScrollBy, TargetId,
    WindowTraits,
};
use crate::{Game, area_stream, spawner};

pub(crate) const TRAVEL_ID: &str = "openhero_travel";
pub(crate) const SPAWNER_ID: &str = "openhero_spawner";

pub(crate) const TRAVEL_SHELL_SIZE: [f32; 2] = [860.0, 620.0];
pub(crate) const SPAWNER_SHELL_SIZE: [f32; 2] = [920.0, 680.0];

#[derive(Component)]
pub(crate) struct TravelDockRoot;

#[derive(Component)]
pub(crate) struct SpawnerDockRoot;

#[derive(Default)]
struct DockSlot {
    root: Option<Entity>,
    fingerprint: u64,
    was_res_open: bool,
    was_win_open: bool,
    /// The row that had the gamepad's focus in the last frame.
    focused: Option<TargetId>,
}

const LIST: &str = "rows";

/// The heights of what stands around the list, and the gap between the parts.
/// All sizes here are in SWTOR's own interface pixels.
const TITLE_HEIGHT: f32 = 20.0;
const FILTER_HEIGHT: f32 = 28.0;
const HINT_HEIGHT: f32 = 32.0;
const PADDING: f32 = 12.0;
const GAP: f32 = 8.0;

/// The edge of the panel's art is a little outside of the panel.
const PANEL_EDGE: OverflowClipMargin = OverflowClipMargin::border_box().with_margin(3.0);

/// The height of a row. The list always has room for all the rows that a
/// [`Picker`] shows, because the row with the cursor can be the last of them.
fn row_height(window: &str) -> f32 {
    let size = if window == TRAVEL_ID {
        TRAVEL_SHELL_SIZE
    } else {
        SPAWNER_SHELL_SIZE
    };
    let [_, top, _, bottom] = docks::insets(window);
    let around = 2.0 * PADDING + TITLE_HEIGHT + FILTER_HEIGHT + HINT_HEIGHT + 4.0 * GAP + 1.0;
    (size[1] - top - bottom - around) / ROWS as f32
}

/// The rows that a list shows, for the menu focus and the scroll bar.
#[derive(Debug, Clone, PartialEq, Default)]
struct Shown {
    /// The name of each row shown.
    ids: Vec<TargetId>,
    /// The place of the cursor among them.
    cursor: usize,
    /// There are rows above the first one shown, and below the last one.
    before: bool,
    after: bool,
    /// The place of the first row shown in the whole list, and the length of
    /// that list.
    top: usize,
    total: usize,
}

impl Shown {
    /// The upper edge and the height of the scroll bar's thumb, in percent of
    /// the track. There is none while the whole list shows.
    fn thumb(&self) -> Option<(f32, f32)> {
        if self.total <= self.ids.len() {
            return None;
        }
        let hidden = (self.total - self.ids.len()) as f32;
        // A long list still has a thumb that can be seen.
        let height = (self.ids.len() as f32 / self.total as f32).max(0.05);
        let at = (self.top as f32 / hidden).min(1.0);
        Some((at * (1.0 - height) * 100.0, height * 100.0))
    }
}

/// A row is named after its area, enemy or taxi, so it keeps its name while
/// the list scrolls or is filtered.
fn shown(p: &Picker) -> Shown {
    if !p.in_spawn_menu() {
        let rows = p.window();
        return Shown {
            cursor: p.selected.saturating_sub(rows.start),
            before: rows.start > 0,
            after: rows.end < p.rows.len(),
            top: rows.start,
            total: p.rows.len(),
            ids: p.rows[rows]
                .iter()
                .map(|area| TargetId::of("row", &area.id))
                .collect(),
        };
    }
    let Some((area, chosen)) = p.chosen_spawn() else {
        return Shown::default();
    };
    // The taxi list tells only which row is chosen, so a copy walks along it.
    let mut walk = p.clone();
    walk.first();
    let mut all = Vec::new();
    while let Some((_, point)) = walk.chosen_spawn() {
        if all.last() == Some(&point) {
            break;
        }
        all.push(point);
        walk.step(1);
    }
    let lines = p.lines();
    let cursor = lines
        .iter()
        .position(|line| line.starts_with("> "))
        .unwrap_or(0);
    let at = all.iter().position(|point| *point == chosen).unwrap_or(0);
    let top = at.saturating_sub(cursor);
    let name = |point: &Option<swtor_world::areas::TaxiPoint>| match point {
        // Two taxis of an area can have the same name.
        Some(t) => format!("{}/{} {:?}", area.id, t.name, t.position),
        None => format!("{}/arrival", area.id),
    };
    Shown {
        ids: all
            .iter()
            .skip(top)
            .take(lines.len())
            .map(|point| TargetId::of("row", name(point)))
            .collect(),
        cursor,
        before: top > 0,
        after: top + lines.len() < all.len(),
        top,
        total: all.len(),
    }
}

/// What the gamepad asks of a list this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// A on a row.
    Choose,
    /// B.
    Close,
}

/// The gamepad and the shared menu focus, for both lists.
#[derive(SystemParam)]
pub(crate) struct PickerPad<'w, 's> {
    menus: FrameMenus<'w, 's>,
    hand: MenuHand<'w, 's>,
    presses: MessageReader<'w, 's, MenuPress>,
    scrolls: MessageReader<'w, 's, MenuScroll>,
    area_play: Option<Res<'w, viewer::AreaPlay>>,
    install: Option<Res<'w, viewer::SharedInstall>>,
    drawn: Option<Res<'w, viewer::drawn::DrawnFrames>>,
}

impl PickerPad<'_, '_> {
    /// Moves the cursor of a list with the focus, and gives what else the
    /// gamepad asks. The mouse has no effect on these lists.
    fn work(
        &mut self,
        window: &'static str,
        (presses, scrolls): (&[MenuPress], &[MenuScroll]),
        last: &mut Option<TargetId>,
        p: &mut Mut<Picker>,
    ) -> Option<Asked> {
        self.menus.set_traits(
            window,
            WindowTraits {
                has_pages: true,
                ..default()
            },
        );
        let mut asked = None;
        let mut turned = false;
        for press in presses.iter().filter(|m| m.is_for(window)) {
            match press.act {
                MenuAct::Close => asked = Some(Asked::Close),
                MenuAct::Page(by) => {
                    p.page(by as isize);
                    turned = true;
                }
                _ => {}
            }
        }
        let focused = self.menus.focused(window).cloned();
        let row = |p: &Picker| {
            let id = focused.as_ref()?;
            let shown = shown(p);
            let at = shown.ids.iter().position(|row| row == id)?;
            Some(at as isize - shown.cursor as isize)
        };
        if turned {
            let shown = shown(p);
            if let Some(id) = shown.ids.get(shown.cursor) {
                self.menus.go_to(window, id.clone());
            }
        } else {
            // Only a focus that has moved takes the cursor along. The arrow
            // keys can move the cursor away from it.
            if focused != *last
                && let Some(by) = row(p).filter(|by| *by != 0)
            {
                p.step(by);
            }
            for scroll in scrolls.iter().filter(|s| s.window == *window) {
                if let ScrollBy::Row { dir, .. } = &scroll.by {
                    p.step(dir.sign() as isize);
                }
            }
        }
        if self.menus.is_pad()
            && self.hand.just_pressed(MouseButton::Left)
            && let Some(by) = row(p)
        {
            if by != 0 {
                p.step(by);
            }
            asked = Some(Asked::Choose);
        }
        // X on the filter bar.
        if self.menus.is_pad()
            && self.hand.just_pressed(MouseButton::Right)
            && focused == Some(TargetId::from("filter"))
        {
            p.clear();
        }
        *last = focused;
        asked
    }

    /// Opens the area that the cursor is on, or the list of its taxis, as the
    /// Enter key does in `combat_input::picker`.
    fn choose_area(&self, commands: &mut Commands, game: &mut Game, p: &mut Picker) {
        let (area, taxi) = if p.in_spawn_menu() {
            let Some(chosen) = p.chosen_spawn() else {
                return;
            };
            chosen
        } else {
            let Some(area) = p.chosen().cloned() else {
                return;
            };
            let install = self.install.as_deref();
            let taxis = install
                .map(|install| swtor_world::areas::taxi_points(&install.0, &area.id))
                .unwrap_or_default();
            if !taxis.is_empty() {
                p.open_spawn_menu(area, taxis);
                return;
            }
            (area, None)
        };
        let Some(drawn) = self.drawn.as_deref() else {
            return;
        };
        commands.remove_resource::<Picker>();
        commands.remove_resource::<openhero_state::Picking>();
        game.log.push(match &taxi {
            Some(t) => format!("Opening {} at {}", area.label(), t.name),
            None => format!("Opening {}", area.label()),
        });
        let choice = openhero_state::AreaChoice {
            id: area.id,
            spawn: taxi,
        };
        let name = area.name;
        if self.area_play.is_some() {
            commands.queue(move |world: &mut World| {
                viewer_area::area_switch::switch_area(world, choice, Some(name));
            });
        } else {
            viewer_area::area_stream::begin_load(commands, drawn, choice, Some(&name));
        }
    }
}

#[derive(Resource, Default)]
pub(crate) struct PickerDockState {
    travel: DockSlot,
    spawner: DockSlot,
}

fn ensure_registered(overlay: &mut Overlay) {
    for id in [TRAVEL_ID, SPAWNER_ID] {
        overlay.windows.register_rust_frame(id, true, true);
    }
}

fn sync_window_pair(
    slot: &mut DockSlot,
    overlay: &mut Overlay,
    rust_frames: &mut RustWindowFrames,
    stage: Vec2,
    menu_id: &str,
    res_open: bool,
) -> (bool, bool) {
    ensure_registered(overlay);
    let win_open = overlay.windows.is_open(menu_id);
    let mut close_res = false;
    let mut open_res = false;

    if !slot.was_res_open && res_open {
        if !win_open {
            overlay.windows.toggle(menu_id, &overlay.thread);
            rust_frames.open(menu_id, stage);
        }
    } else if slot.was_res_open && !res_open {
        if win_open {
            overlay.windows.set_open(menu_id, false);
            rust_frames.close(menu_id);
        }
    } else if slot.was_win_open && !win_open && res_open {
        close_res = true;
    } else if !slot.was_win_open && win_open && !res_open {
        open_res = true;
    }

    let now_res_open = res_open && !close_res;
    slot.was_res_open = now_res_open;
    slot.was_win_open = overlay.windows.is_open(menu_id);
    (close_res, open_res)
}

fn list_fingerprint(
    title: &str,
    filter: &str,
    count_label: &str,
    rows: &[String],
    hint: &str,
    has_font: bool,
    scale: f32,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    title.hash(&mut h);
    filter.hash(&mut h);
    count_label.hash(&mut h);
    rows.hash(&mut h);
    hint.hash(&mut h);
    has_font.hash(&mut h);
    scale.to_bits().hash(&mut h);
    h.finish()
}

#[allow(clippy::too_many_arguments)]
fn populate_pick_list(
    commands: &mut Commands,
    root: Entity,
    title: &str,
    filter: &str,
    count_label: &str,
    rows: &[String],
    hint: &str,
    font: Option<&Handle<Font>>,
    scale: f32,
    (window, shown): (&str, &Shown),
) {
    let style = Style::new(scale, font.cloned(), None);
    commands
        .entity(root)
        .despawn_children()
        .with_children(|parent| {
            let node = Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: style.px(GAP),
                padding: UiRect::all(style.px(PADDING)),
                ..default()
            };
            widgets::panel(parent, &style, node, Part::ContentFrame, Look::Normal).with_children(
                |panel| {
                    fill_pick_list(
                        panel,
                        &style,
                        (title, filter, count_label),
                        rows,
                        hint,
                        (window, shown),
                    );
                },
            );
        });
}

/// What stands on the panel of a list.
fn fill_pick_list(
    parent: &mut ChildSpawnerCommands,
    style: &Style,
    (title, filter, count_label): (&str, &str, &str),
    rows: &[String],
    hint: &str,
    (window, shown): (&str, &Shown),
) {
    // The mouse has no effect on these lists, so nothing lights up under it.
    let state = |selected: bool| RetailControl {
        selected,
        pointer: Some(PointerState::Up),
        ..default()
    };
    let strip = |height: f32| Node {
        width: Val::Percent(100.0),
        height: style.px(height),
        align_items: AlignItems::Center,
        column_gap: style.px(GAP),
        flex_shrink: 0.0,
        ..default()
    };
    parent.spawn(strip(TITLE_HEIGHT)).with_children(|hdr| {
        // A long filter makes the title long.
        hdr.spawn(Node {
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_width: Val::Px(0.0),
            overflow: Overflow::clip(),
            ..default()
        })
        .with_children(|hdr| {
            widgets::heading(hdr, style, Node::default(), title);
        });
        widgets::label(hdr, style, Node::default(), count_label, VALUE);
    });

    parent.spawn(strip(FILTER_HEIGHT)).with_children(|bar| {
        widgets::label(bar, style, Node::default(), "FILTER:", TEXT);
        let node = Node {
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_width: Val::Px(0.0),
            height: Val::Percent(100.0),
            ..default()
        };
        let on = state(!filter.is_empty());
        let hint = "Type to filter...";
        widgets::text_input(bar, style, node, filter, hint, on).insert(
            MenuTarget::new(window, "filter")
                .click("Type")
                .text()
                .second("Clear filter"),
        );
    });

    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_height: Val::Px(0.0),
            column_gap: style.px(GAP),
            ..default()
        })
        .with_children(|area| {
            pick_rows(area, style, rows, (window, shown), &state);
            scroll_mark(area, style, shown);
        });

    let line = Node {
        width: Val::Percent(100.0),
        height: style.px(1.0),
        flex_shrink: 0.0,
        ..default()
    };
    widgets::divider(parent, style, line, Part::DividerFade);
    // A hint of one line stands in the middle of the strip as well.
    parent.spawn(strip(HINT_HEIGHT)).with_children(|strip| {
        widgets::small_label(strip, style, Node::default(), hint, TEXT);
    });
}

/// The rows of a list, each with the line over it that SWTOR's ability list
/// has.
fn pick_rows(
    area: &mut ChildSpawnerCommands,
    style: &Style,
    rows: &[String],
    (window, shown): (&str, &Shown),
    state: &impl Fn(bool) -> RetailControl,
) {
    let height = row_height(window);
    // SWTOR's row is 58 high. This one is lower, and its art shrinks with it.
    let low = Style {
        scale: style.scale * height / Part::ListRowWide.natural_size().y,
        ..style.clone()
    };
    area.spawn((
        Node {
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_width: Val::Px(0.0),
            flex_direction: FlexDirection::Column,
            overflow: Overflow::clip(),
            ..default()
        },
        MenuList {
            window: window.into(),
            list: LIST.into(),
            axis: Axis::Down,
            before: shown.before,
            after: shown.after,
        },
    ))
    .with_children(|list| {
        for (at, line) in rows.iter().enumerate() {
            // The text marks the cursor's row with "> ". Here the look of the row
            // does that.
            let picked = line.starts_with("> ");
            let name = line.strip_prefix("> ").unwrap_or(line).trim_start();
            let node = Node {
                width: Val::Percent(100.0),
                height: style.px(height),
                align_items: AlignItems::Center,
                // The band of a chosen row begins here.
                padding: UiRect::horizontal(low.px(76.0)),
                flex_shrink: 0.0,
                ..default()
            };
            let mut row = widgets::list_row(list, &low, node, Part::ListRowWide, "", state(picked));
            if !picked {
                // SWTOR's row is only its text until it is chosen.
                row.insert(BackgroundColor(Color::NONE));
            }
            if let Some(id) = shown.ids.get(at) {
                let target = MenuTarget::new(window, id.clone())
                    .in_list(LIST)
                    .click("Choose");
                row.insert(if picked { target.first() } else { target });
            }
            row.with_children(|row| {
                let colour = if picked { HEADING } else { TEXT };
                if picked {
                    // The band of a low row is faint, so an arrow helps the eye.
                    row.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: style.px(8.0),
                            top: style.px((height - 20.0) * 0.5),
                            width: style.px(20.0),
                            height: style.px(20.0),
                            ..default()
                        },
                        style.part(Part::Glyph("arrow_right")),
                    ));
                }
                widgets::label(row, style, Node::default(), name, colour);
            });
        }
    });
}

/// The thin scroll bar beside a list. It only shows where the list is, because
/// the keys and the gamepad move these lists and the mouse does not.
fn scroll_mark(area: &mut ChildSpawnerCommands, style: &Style, shown: &Shown) {
    area.spawn((
        Node {
            width: style.px(11.0),
            height: Val::Percent(100.0),
            flex_shrink: 0.0,
            ..default()
        },
        style.part(Part::ScrollTrackThin),
        BackgroundColor(ui_theme::INPUT_BG),
    ))
    .with_children(|track| {
        let Some((top, height)) = shown.thumb() else {
            return;
        };
        track.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: style.px(2.0),
                width: style.px(7.0),
                top: Val::Percent(top),
                height: Val::Percent(height),
                ..default()
            },
            style.part(Part::ScrollThumbThin),
            BackgroundColor(ui_theme::BORDER_ACCENT),
        ));
    });
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn update_docks(
    mut commands: Commands,
    mut state: ResMut<PickerDockState>,
    mut overlay: Option<ResMut<Overlay>>,
    mut game: ResMut<Game>,
    mut picker: Option<ResMut<Picker>>,
    mut enemy_picker: Option<ResMut<spawner::EnemyPicker>>,
    font: Option<Res<GameUiFont>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut rust_frames: ResMut<RustWindowFrames>,
    mut roots: Query<(Entity, &mut Node, &mut Visibility, &mut GlobalZIndex)>,
    ui_scale: Res<UiScale>,
    mut pad: PickerPad,
) {
    let presses: Vec<MenuPress> = pad.presses.read().cloned().collect();
    let scrolls: Vec<MenuScroll> = pad.scrolls.read().cloned().collect();
    let Some(overlay) = overlay.as_deref_mut() else {
        return;
    };
    let font_handle = font.as_deref().and_then(|f| f.0.clone());
    let stage = windows
        .single()
        .map(|w| Vec2::new(w.width().max(1.0), w.height().max(1.0)))
        .unwrap_or_else(|_| Vec2::new(1920.0, 1080.0));

    // 1. Map selection (`openhero_travel`)
    let (close_travel, open_travel) = sync_window_pair(
        &mut state.travel,
        overlay,
        &mut rust_frames,
        stage,
        TRAVEL_ID,
        picker.is_some(),
    );
    if close_travel {
        commands.remove_resource::<Picker>();
        commands.remove_resource::<openhero_state::Picking>();
    } else if open_travel {
        commands.insert_resource(area_stream::OpenPickerRequest);
    }

    // 2. NPC spawner (`openhero_spawner`)
    let (close_spawner, open_spawner) = sync_window_pair(
        &mut state.spawner,
        overlay,
        &mut rust_frames,
        stage,
        SPAWNER_ID,
        enemy_picker.is_some(),
    );
    if close_spawner {
        spawner::close(&mut commands, &mut game);
    } else if open_spawner {
        commands.insert_resource(spawner::OpenRequest);
    }

    // 3. Layout & populate docked Bevy panels
    let modal_blocked = !overlay.shown || overlay.modal_open();

    // What the gamepad does. The lists have targets only while they are drawn
    // here, but B closes them all the same.
    if let Some(areas) = picker.as_mut().filter(|_| !close_travel) {
        let mut p = areas.reborrow();
        match pad.work(
            TRAVEL_ID,
            (&presses, &scrolls),
            &mut state.travel.focused,
            &mut p,
        ) {
            Some(Asked::Choose) => pad.choose_area(&mut commands, &mut game, &mut p),
            // At the start of the program there is no game behind the list,
            // and only the Escape key leaves the program.
            Some(Asked::Close) if !p.close_spawn_menu() && pad.area_play.is_some() => {
                commands.remove_resource::<Picker>();
                commands.remove_resource::<openhero_state::Picking>();
            }
            _ => {}
        }
    }
    if let Some(enemies) = enemy_picker.as_mut().filter(|_| !close_spawner) {
        let mut p = enemies.reborrow().map_unchanged(|e| &mut e.0);
        match pad.work(
            SPAWNER_ID,
            (&presses, &scrolls),
            &mut state.spawner.focused,
            &mut p,
        ) {
            Some(Asked::Choose) => {
                if let Some(record) = p.chosen() {
                    commands.insert_resource(spawner::SpawnRequest(record.id.clone()));
                }
            }
            Some(Asked::Close) => spawner::close(&mut commands, &mut game),
            None => {}
        }
    }

    // Travel dock
    let travel_rect = (!modal_blocked && !close_travel && picker.is_some())
        .then(|| docks::modern_window_dock_frac(&rust_frames, stage, TRAVEL_ID))
        .flatten();
    if let Some(frac) = travel_rect
        && let Some(p) = picker.as_deref()
    {
        let scale =
            docks::panel_content_scale(TRAVEL_ID, TRAVEL_SHELL_SIZE, stage, ui_scale.0, frac);
        let (scale, frac) = (steady(scale), even_inside(frac, stage));
        let root = match state.travel.root {
            Some(e) => e,
            None => {
                let e = commands
                    .spawn((
                        TravelDockRoot,
                        GlobalZIndex(20),
                        Node {
                            position_type: PositionType::Absolute,
                            overflow: Overflow::clip(),
                            overflow_clip_margin: PANEL_EDGE,
                            ..default()
                        },
                        Visibility::Hidden,
                    ))
                    .id();
                state.travel.root = Some(e);
                e
            }
        };
        if let Ok((_, mut node, mut vis, mut z)) = roots.get_mut(root) {
            node.left = Val::Percent(frac[0] * 100.0);
            node.top = Val::Percent(frac[1] * 100.0);
            node.width = Val::Percent((frac[2] - frac[0]).max(0.01) * 100.0);
            node.height = Val::Percent((frac[3] - frac[1]).max(0.01) * 100.0);
            z.set_if_neq(GlobalZIndex(rust_frames.content_z_index(TRAVEL_ID)));
            *vis = Visibility::Inherited;
        }
        let title = p.title();
        let filter = p.filter();
        let count_label = format!("{} / {}", p.len(), p.total());
        let rows = p.lines();
        let hint = p.hint();
        let fp = list_fingerprint(
            &title,
            filter,
            &count_label,
            &rows,
            hint,
            font_handle.is_some(),
            scale,
        );
        if state.travel.fingerprint != fp {
            state.travel.fingerprint = fp;
            populate_pick_list(
                &mut commands,
                root,
                &title,
                filter,
                &count_label,
                &rows,
                hint,
                font_handle.as_ref(),
                scale,
                (TRAVEL_ID, &shown(p)),
            );
        }
    } else if let Some(root) = state.travel.root
        && let Ok((_, _, mut vis, _)) = roots.get_mut(root)
    {
        *vis = Visibility::Hidden;
    }

    // Spawner dock
    let spawner_rect = (!modal_blocked && !close_spawner && enemy_picker.is_some())
        .then(|| docks::modern_window_dock_frac(&rust_frames, stage, SPAWNER_ID))
        .flatten();
    if let Some(frac) = spawner_rect
        && let Some(ep) = enemy_picker.as_deref()
    {
        let scale =
            docks::panel_content_scale(SPAWNER_ID, SPAWNER_SHELL_SIZE, stage, ui_scale.0, frac);
        let (scale, frac) = (steady(scale), even_inside(frac, stage));
        let root = match state.spawner.root {
            Some(e) => e,
            None => {
                let e = commands
                    .spawn((
                        SpawnerDockRoot,
                        GlobalZIndex(20),
                        Node {
                            position_type: PositionType::Absolute,
                            overflow: Overflow::clip(),
                            overflow_clip_margin: PANEL_EDGE,
                            ..default()
                        },
                        Visibility::Hidden,
                    ))
                    .id();
                state.spawner.root = Some(e);
                e
            }
        };
        if let Ok((_, mut node, mut vis, mut z)) = roots.get_mut(root) {
            node.left = Val::Percent(frac[0] * 100.0);
            node.top = Val::Percent(frac[1] * 100.0);
            node.width = Val::Percent((frac[2] - frac[0]).max(0.01) * 100.0);
            node.height = Val::Percent((frac[3] - frac[1]).max(0.01) * 100.0);
            z.set_if_neq(GlobalZIndex(rust_frames.content_z_index(SPAWNER_ID)));
            *vis = Visibility::Inherited;
        }
        let pl = spawner::pick_list(ep);
        let filter = ep.0.filter();
        let count_label = format!("{} / {}", ep.0.len(), ep.0.total());
        let fp = list_fingerprint(
            &pl.title,
            filter,
            &count_label,
            &pl.rows,
            &pl.hint,
            font_handle.is_some(),
            scale,
        );
        if state.spawner.fingerprint != fp {
            state.spawner.fingerprint = fp;
            populate_pick_list(
                &mut commands,
                root,
                &pl.title,
                filter,
                &count_label,
                &pl.rows,
                &pl.hint,
                font_handle.as_ref(),
                scale,
                (SPAWNER_ID, &shown(&ep.0)),
            );
        }
    } else if let Some(root) = state.spawner.root
        && let Ok((_, _, mut vis, _)) = roots.get_mut(root)
    {
        *vis = Visibility::Hidden;
    }
}

#[cfg(test)]
mod tests {
    use swtor_world::arealist::Area;
    use swtor_world::areas::TaxiPoint;

    use super::*;
    use crate::flash::window_frame::pad_tests::{assert_all_reached, drawn, laid_out};

    fn picker(count: usize) -> Picker {
        let areas: Vec<Area> = (0..count)
            .map(|n| Area {
                id: format!("{n:03}"),
                name: format!("area {n:03}"),
            })
            .collect();
        Picker::new(&areas)
    }

    fn taxi(name: &str, x: f32) -> TaxiPoint {
        TaxiPoint {
            name: name.to_string(),
            position: [x, 0.0, 0.0],
            rotation: [0.0; 3],
        }
    }

    #[test]
    fn a_row_keeps_its_name_while_the_list_scrolls() {
        let mut p = picker(40);
        let top = shown(&p);
        assert_eq!((top.cursor, top.before, top.after), (0, false, true));
        assert_eq!(top.ids.len(), ROWS);
        p.step(20);
        let middle = shown(&p);
        assert_eq!((middle.before, middle.after), (true, true));
        assert_eq!(middle.ids[middle.cursor], TargetId::of("row", "020"));
        assert_eq!(middle.ids[0], top.ids[5]);
        p.last();
        assert_eq!((shown(&p).before, shown(&p).after), (true, false));
    }

    #[test]
    fn the_scroll_bar_goes_from_one_end_of_the_list_to_the_other() {
        let mut p = picker(40);
        assert_eq!(shown(&p).thumb(), Some((0.0, 40.0)));
        p.last();
        let (top, height) = shown(&p).thumb().unwrap();
        assert!((top + height - 100.0).abs() < 1e-3);
        // Everything shows, or there is nothing to show.
        assert_eq!(shown(&picker(3)).thumb(), None);
        assert_eq!(Shown::default().thumb(), None);
        // A very long list keeps a thumb that can be seen.
        assert!(shown(&picker(900)).thumb().unwrap().1 >= 5.0);
    }

    #[test]
    fn every_row_shows_in_full() {
        for (window, size) in [
            (TRAVEL_ID, TRAVEL_SHELL_SIZE),
            (SPAWNER_ID, SPAWNER_SHELL_SIZE),
        ] {
            let mut p = picker(40);
            p.last();
            let [left, top, right, bottom] = docks::insets(window);
            let inside = Vec2::new(size[0] - left - right, size[1] - top - bottom);
            let mut app = drawn(inside.as_uvec2(), |commands| {
                draw_list(commands, window, &p);
            });
            let world = app.world_mut();
            let place = |node: &ComputedNode, at: &UiGlobalTransform| {
                Rect::from_center_size(at.translation, node.size())
            };
            let lists: Vec<Rect> = world
                .query_filtered::<(&ComputedNode, &UiGlobalTransform), With<MenuList>>()
                .iter(world)
                .map(|(node, at)| place(node, at))
                .collect();
            let [list] = lists[..] else {
                panic!("{window} has {} lists", lists.len());
            };
            let mut rows = 0;
            let mut targets = world.query::<(&MenuTarget, &ComputedNode, &UiGlobalTransform)>();
            for (target, node, at) in targets.iter(world) {
                if target.key.id == TargetId::from("filter") {
                    continue;
                }
                let row = place(node, at);
                // The layout rounds to whole pixels.
                assert!(row.height() >= 20.0, "{window}: {row:?}");
                assert!(
                    row.min.y >= list.min.y - 1.0 && row.max.y <= list.max.y + 1.0,
                    "{window}: {row:?} is not in {list:?}"
                );
                rows += 1;
            }
            assert_eq!(rows, ROWS);
        }
    }

    /// Draws a list as its window does, over the whole screen.
    fn draw_list(commands: &mut Commands, window: &str, p: &Picker) {
        let root = commands
            .spawn(Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                overflow: Overflow::clip(),
                ..default()
            })
            .id();
        populate_pick_list(
            commands,
            root,
            &p.title(),
            p.filter(),
            "40 / 40",
            &p.lines(),
            p.hint(),
            None,
            1.0,
            (window, &shown(p)),
        );
    }

    #[test]
    fn two_taxis_with_one_name_are_two_rows() {
        let mut p = picker(1);
        let mut taxis = vec![taxi("Port", 1.0), taxi("Port", 2.0)];
        taxis.extend((0..30).map(|n| taxi(&format!("Stop {n}"), 3.0 + n as f32)));
        p.open_spawn_menu(p.rows[0].clone(), taxis);
        let top = shown(&p);
        assert_eq!((top.ids.len(), top.cursor), (ROWS, 0));
        assert_eq!((top.before, top.after), (false, true));
        assert_ne!(top.ids[1], top.ids[2]);
        p.step(20);
        let middle = shown(&p);
        assert_eq!((middle.before, middle.after), (true, true));
        assert_eq!(middle.ids[0], top.ids[5]);
        p.last();
        assert!(!shown(&p).after);
        // The look at the list has not moved it.
        assert_eq!(p.chosen_spawn().unwrap().1.unwrap().name, "Stop 29");
    }

    #[test]
    fn the_dpad_reaches_the_filter_and_every_row() {
        for (window, size) in [
            (TRAVEL_ID, TRAVEL_SHELL_SIZE),
            (SPAWNER_ID, SPAWNER_SHELL_SIZE),
        ] {
            let mut p = picker(40);
            p.step(20);
            let parts = laid_out(Vec2::from(size).as_uvec2(), |commands| {
                draw_list(commands, window, &p);
            });
            // The rows beyond the ones shown need the list to scroll, so the
            // layout here has only these.
            assert_eq!(parts.len(), ROWS + 1);
            let start = assert_all_reached(window, window, &parts);
            assert_eq!(start, Some(TargetId::of("row", "020")));
        }
    }
}
