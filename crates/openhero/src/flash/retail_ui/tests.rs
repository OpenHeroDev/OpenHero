use std::collections::HashSet;
use std::sync::Arc;

use bevy::prelude::*;

use super::dress::{RetailArt, RetailDress, art_node};
use super::parts::{Face, Group, Pose, label_colour};
use super::sheet::{Cell, Cells, STEPS, finest_for, pack, plan, read_group, step_for};
use super::widgets::{self as ui, Slot, Style};
use super::*;
use crate::flash::window_frame::pad_tests::drawn;

const SCREEN: UVec2 = UVec2::new(1500, 1300);
const GROUPS: [Group; 2] = [Group::Controls, Group::Frames];
const PLAIN: Color = Color::srgb(0.5, 0.25, 0.125);

/// The places of all pictures, as if the movies had every label.
fn cells(group: Group, step: f32) -> Cells {
    let mut cells = Cells::new();
    for piece in plan(group, step, &|_, _, _| true).pieces {
        let corner = piece.at.as_vec2();
        let cell = Cell {
            rect: Rect::from_corners(corner, corner + piece.size.as_vec2()),
            blank: piece.pose == Pose::Blank,
            fade: 0.0,
        };
        let held = cells.entry((piece.part, piece.look)).or_insert([cell; 8]);
        for face in piece.faces {
            held[face] = cell;
        }
    }
    cells
}

/// Put sheets without real pictures into an app.
fn with_art(app: &mut App) {
    add_systems(app);
    let mut sheets = app.world_mut().resource_mut::<RetailSheets>();
    for group in GROUPS {
        sheets.put(group, 1.0, cells(group, 1.0));
    }
    for _ in 0..3 {
        app.update();
    }
}

/// An app with one control that has a label and a plain colour.
fn one_control(part: Part, control: RetailControl) -> (App, Entity) {
    let mut app = drawn(SCREEN, |_| {});
    let node = Node {
        width: Val::Px(200.0),
        height: Val::Px(40.0),
        ..default()
    };
    let made = app
        .world_mut()
        .spawn((
            node,
            RetailPart::new(part, 1.0),
            control,
            BackgroundColor(PLAIN),
            BorderColor::all(PLAIN),
            children![(Text::new("Label"), RetailLabel)],
        ))
        .id();
    (app, made)
}

fn art_of(app: &App, owner: Entity) -> Option<Entity> {
    let first = app.world().get::<Children>(owner)?.first().copied()?;
    app.world().get::<RetailArt>(first).map(|_| first)
}

/// The part of the sheet that a control shows.
fn shown(app: &App, owner: Entity) -> Option<Rect> {
    let art = art_of(app, owner)?;
    app.world().get::<ImageNode>(art)?.rect
}

fn label_of(app: &App, owner: Entity) -> Color {
    let world = app.world();
    let mut open = vec![owner];
    while let Some(at) = open.pop() {
        if world.get::<RetailLabel>(at).is_some() {
            return world.get::<TextColor>(at).expect("the colour").0;
        }
        open.extend(world.get::<Children>(at).into_iter().flatten());
    }
    panic!("there is no label")
}

/// One of every widget, in several states.
fn board(commands: &mut Commands, style: &Style) {
    let px = |n: f32| style.px(n);
    let sized = |w: f32, h: f32| Node {
        width: px(w),
        height: px(h),
        flex_shrink: 0.0,
        ..default()
    };
    let states = || {
        let face = |selected, disabled, pointer| RetailControl {
            selected,
            disabled,
            pointer: Some(pointer),
            ..default()
        };
        [
            face(false, false, PointerState::Up),
            face(false, false, PointerState::Over),
            face(false, false, PointerState::Down),
            face(false, true, PointerState::Up),
            face(true, false, PointerState::Up),
            face(true, false, PointerState::Over),
        ]
    };
    let root = Node {
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        padding: UiRect::all(px(16.0)),
        column_gap: px(14.0),
        row_gap: px(12.0),
        flex_wrap: FlexWrap::Wrap,
        align_content: AlignContent::FlexStart,
        ..default()
    };
    commands.spawn(root).with_children(|to| {
        for part in [
            Part::ButtonPlain,
            Part::ButtonNotched,
            Part::ButtonNotchedBig,
            Part::ButtonGold,
            Part::ButtonRed,
            Part::ButtonGreen,
        ] {
            for state in states() {
                ui::button(to, style, sized(150.0, 30.0), part, "Accept", state);
            }
        }
        for part in [Part::TabTop, Part::TabSub, Part::TabVendor, Part::TabBottom] {
            for state in states() {
                ui::tab(to, style, sized(150.0, 30.0), part, "Armor", state);
            }
        }
        for state in states() {
            ui::icon_button(to, style, sized(29.0, 29.0), "search", state.clone());
            ui::close_button(
                to,
                style,
                sized(27.0, 27.0),
                Part::FrameClose,
                state.clone(),
            );
            ui::close_button(
                to,
                style,
                sized(26.0, 25.0),
                Part::FrameCloseOld,
                state.clone(),
            );
            ui::checkbox(to, style, sized(90.0, 24.0), "Check", state.clone());
            ui::radio(to, style, sized(90.0, 24.0), "Radio", state.clone());
        }
        for state in states() {
            ui::slider(to, style, sized(220.0, 26.0), 0.4, state);
        }
        for state in states() {
            ui::dropdown(to, style, sized(200.0, 28.0), "Choice", state.clone());
            ui::text_input(to, style, sized(200.0, 28.0), "", "Search", state);
        }
        for part in [Part::ListRow, Part::ListRowWide, Part::SaveRow] {
            for state in states() {
                let height = if part == Part::ListRow { 30.0 } else { 58.0 };
                ui::list_row(to, style, sized(220.0, height), part, "A row", state);
            }
        }
        ui::dropdown_list(to, style, sized(180.0, 130.0)).with_children(|list| {
            let column = Node {
                flex_direction: FlexDirection::Column,
                flex_grow: 1.0,
                ..default()
            };
            list.spawn(column).with_children(|list| {
                for state in states().into_iter().take(4) {
                    let row = Node {
                        height: px(30.0),
                        ..default()
                    };
                    ui::dropdown_row(list, style, row, "Choice", state);
                }
            });
        });
        for thin in [false, true] {
            let width = if thin { 11.0 } else { 20.0 };
            let scroll = RetailScroll {
                at: 0.5,
                shown: 0.4,
            };
            ui::scroll_bar(to, style, sized(width, 130.0), thin, scroll);
        }
        for part in [
            Part::ContentFrame,
            Part::SubWindow,
            Part::SubWindowHeader,
            Part::PreferencesLeft,
            Part::PreferencesRight,
            Part::FrameDialog,
            Part::FrameStandard,
            Part::FrameSmall,
            Part::FrameTabStrip,
        ] {
            ui::panel(to, style, sized(200.0, 130.0), part, Look::Normal);
        }
        ui::header(to, style, sized(200.0, 28.0), "Header");
        ui::divider(to, style, sized(200.0, 1.0), Part::Divider);
        ui::divider(to, style, sized(200.0, 1.0), Part::DividerFade);
        ui::divider(to, style, sized(200.0, 1.0), Part::DividerRow);
        ui::divider(to, style, sized(200.0, 1.2), Part::TooltipRule);
        ui::divider(to, style, sized(1.0, 50.0), Part::DividerVertical);
        for (state, quality) in states().into_iter().zip(Quality::ALL) {
            for quick in [false, true] {
                let slot = Slot {
                    quick,
                    filled: quick,
                    quality: (!quick).then_some(quality),
                };
                ui::slot(to, style, sized(50.0, 50.0), slot, state.clone());
            }
        }
        ui::tooltip(to, style, sized(160.0, 60.0));
        ui::progress_bar(to, style, sized(200.0, 12.0), 0.6);
        ui::label(to, style, Node::default(), "Label", TEXT);
        ui::small_label(to, style, Node::default(), "Small", TEXT);
        ui::heading(to, style, Node::default(), "Heading");
    });
}

/// The place of every node that is not art.
fn places(app: &mut App) -> Vec<(Entity, Vec2, Vec2)> {
    use bevy::ui::UiGlobalTransform;
    let world = app.world_mut();
    let mut places: Vec<_> = world
        .query_filtered::<(Entity, &ComputedNode, &UiGlobalTransform), Without<RetailArt>>()
        .iter(world)
        .map(|(entity, node, at)| (entity, node.size(), at.translation))
        .collect();
    places.sort_by_key(|(entity, ..)| *entity);
    places
}

#[test]
fn the_layout_is_the_same_with_and_without_art() {
    let style = Style::new(1.0, None, None);
    let mut app = drawn(SCREEN, |commands| board(commands, &style));
    let before = places(&mut app);
    assert!(before.len() > 200);
    with_art(&mut app);
    let world = app.world_mut();
    let arts = world.query::<&RetailArt>().iter(world).count();
    assert!(arts > 150, "only {arts} nodes have art");
    assert_eq!(before, places(&mut app));
}

#[test]
fn each_state_has_its_own_picture() {
    let (mut app, made) = one_control(Part::ButtonNotched, RetailControl::default());
    with_art(&mut app);
    let cells = cells(Group::Controls, 1.0);
    let of_button = cells[&(Part::ButtonNotched, Look::Normal)];
    let mut seen = HashSet::new();
    for face in Face::ALL {
        app.world_mut().entity_mut(made).insert(RetailControl {
            selected: face.selected,
            disabled: face.disabled,
            pointer: Some(face.pointer),
            ..default()
        });
        app.update();
        let rect = shown(&app, made).expect("a picture");
        assert_eq!(rect, of_button[face.index()].rect, "{face:?}");
        seen.insert(rect.as_urect().min);
        let label = label_colour(Some(Part::ButtonNotched), face, true);
        assert_eq!(label_of(&app, made), label, "{face:?}");
    }
    assert_eq!(seen.len(), Face::ALL.len());
}

#[test]
fn the_pointer_changes_a_control_unless_it_is_disabled() {
    for disabled in [false, true] {
        let (mut app, made) = one_control(Part::ButtonPlain, RetailControl::disabled(disabled));
        app.world_mut().entity_mut(made).insert(Interaction::None);
        with_art(&mut app);
        let before = shown(&app, made);
        // The focus system of the interface would set it back, because there
        // is no mouse. So this asks the control itself.
        let control = app.world().get::<RetailControl>(made).expect("the control");
        let over = control.face(Some(&Interaction::Hovered));
        let cells = cells(Group::Controls, 1.0);
        let rect = cells[&(Part::ButtonPlain, Look::Normal)][over.index()].rect;
        assert_eq!(before == Some(rect), disabled);
    }
}

#[test]
fn plain_colours_stay_until_the_art_is_there() {
    let (mut app, made) = one_control(Part::ButtonPlain, RetailControl::default());
    add_systems(&mut app);
    app.update();
    app.update();
    let back = |app: &App| app.world().get::<BackgroundColor>(made).unwrap().0;
    let border = |app: &App| *app.world().get::<BorderColor>(made).unwrap();
    assert_eq!(back(&app), PLAIN);
    assert!(art_of(&app, made).is_none());

    let cells = cells(Group::Controls, 1.0);
    let mut sheets = app.world_mut().resource_mut::<RetailSheets>();
    sheets.put(Group::Controls, 1.0, cells);
    app.update();
    assert_eq!(back(&app), Color::NONE);
    assert_eq!(border(&app), BorderColor::all(Color::NONE));
    assert!(art_of(&app, made).is_some());

    // A window that colours its nodes in each frame does not bring them back.
    let mut owner = app.world_mut().entity_mut(made);
    owner.insert(BackgroundColor(PLAIN));
    app.update();
    assert_eq!(back(&app), Color::NONE);
}

#[test]
fn art_returns_after_a_window_despawns_the_children() {
    let (mut app, made) = one_control(Part::ButtonPlain, RetailControl::default());
    with_art(&mut app);
    let before = art_of(&app, made).expect("art");
    app.world_mut()
        .entity_mut(made)
        .despawn_children()
        .with_child(Text::new("New"));
    app.update();
    let after = art_of(&app, made).expect("art is the first child again");
    assert_ne!(before, after);
    let world = app.world_mut();
    assert_eq!(world.query::<&RetailArt>().iter(world).count(), 1);

    // A control that goes away takes its art along.
    app.world_mut().entity_mut(made).despawn();
    app.update();
    let world = app.world_mut();
    assert_eq!(world.query::<&RetailArt>().iter(world).count(), 0);
}

#[test]
fn nodes_that_stay_the_same_cost_nothing() {
    #[derive(Resource, Default)]
    struct Count(usize);

    fn count(
        mut count: ResMut<Count>,
        dresses: Query<(), Changed<RetailDress>>,
        pictures: Query<(), (With<RetailArt>, Or<(Changed<Node>, Changed<ImageNode>)>)>,
        controls: Query<(), Changed<RetailControl>>,
        colours: Query<(), Changed<BackgroundColor>>,
    ) {
        count.0 += dresses.iter().count()
            + pictures.iter().count()
            + controls.iter().count()
            + colours.iter().count();
    }

    let style = Style::new(1.0, None, None);
    let mut app = drawn(SCREEN, |commands| board(commands, &style));
    with_art(&mut app);
    app.init_resource::<Count>().add_systems(Last, count);
    // The first run of the counting system sees every node as new.
    app.update();
    app.world_mut().resource_mut::<Count>().0 = 0;
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(app.world().resource::<Count>().0, 0);
}

#[test]
fn art_hangs_over_the_edge_of_its_node() {
    let art = Part::ButtonPlain.art(Look::Normal);
    let owner = Node {
        border: UiRect::all(Val::Px(1.0)),
        ..default()
    };
    let node = art_node(&owner, &art, 2.0);
    // The rim of the button is 4 pixels inside its picture.
    assert_eq!(node.left, Val::Px(-9.0));
    assert_eq!(node.bottom, Val::Px(-9.0));
    assert_eq!(node.position_type, PositionType::Absolute);
}

#[test]
fn pictures_never_overlap_on_the_sheet() {
    for group in GROUPS {
        for step in STEPS {
            let layout = plan(group, step, &|_, _, _| true);
            let drawn: Vec<_> = layout
                .pieces
                .iter()
                .filter(|piece| piece.size != UVec2::ZERO)
                .collect();
            assert!(!drawn.is_empty());
            assert!(layout.size.max_element() <= 8192, "{group:?} at {step}");
            for (i, a) in drawn.iter().enumerate() {
                let name = (a.part, a.look);
                assert!(a.at.min_element() >= 2, "{name:?}");
                assert!((a.at + a.size + 2).cmple(layout.size).all(), "{name:?}");
                for b in &drawn[i + 1..] {
                    let apart = a.at.x + a.size.x + 2 <= b.at.x
                        || b.at.x + b.size.x + 2 <= a.at.x
                        || a.at.y + a.size.y + 2 <= b.at.y
                        || b.at.y + b.size.y + 2 <= a.at.y;
                    assert!(apart, "{name:?} and {:?}", (b.part, b.look));
                }
            }
        }
    }
    let (places, height) = pack(&[UVec2::new(50, 10), UVec2::new(50, 20)], 100);
    assert_eq!(places, [UVec2::new(2, 24), UVec2::new(2, 2)]);
    assert_eq!(height, 36);
}

#[test]
fn the_cells_of_a_part_fit_into_its_picture() {
    for part in Part::all() {
        for look in part.looks() {
            let art = part.art(look);
            let [left, top, right, bottom] = art.insets;
            let size = art.size();
            assert!(left + right < size.x, "{part:?}");
            assert!(top + bottom < size.y, "{part:?}");
            assert!(art.overhang().iter().all(|side| *side >= 0.0), "{part:?}");
            assert!(art.body_size().min_element() > 0.0, "{part:?}");
        }
    }
}

#[test]
fn the_sheet_is_never_coarser_than_the_screen() {
    for (scale, step) in [
        (0.6, 1.0),
        (1.0, 1.0),
        (1.01, 1.5),
        (1.6, 2.0),
        (2.5, 3.0),
        (4.0, 3.0),
    ] {
        assert_eq!(step_for(scale), step);
    }
}

#[test]
fn large_controls_do_not_have_the_sheet_drawn_again_and_again() {
    let finest = finest_for(1080.0);
    assert_eq!(finest, 2.0);
    let mut sheets = RetailSheets::default();
    sheets.put(Group::Controls, 1.0, cells(Group::Controls, 1.0));
    assert!(sheets.settled());
    // The ability wheel opens.
    sheets.want(Group::Controls, 2.3, finest);
    assert!(!sheets.settled());
    sheets.put(Group::Controls, finest, cells(Group::Controls, finest));
    for scale in [1.0, 2.3, 0.8, 1.4] {
        sheets.want(Group::Controls, scale, finest);
        assert!(sheets.settled(), "{scale}");
    }
    // A smaller screen gets a coarser sheet.
    sheets.want(Group::Controls, 0.7, finest_for(720.0));
    assert!(!sheets.settled());
}

#[test]
fn the_bar_of_a_frame_keeps_its_height_in_the_smallest_windows() {
    // Bevy shrinks the corners of a picture that is larger than its node. The
    // launcher is the narrowest window with this frame, and Select Map is the
    // lowest one.
    for part in [Part::FrameSmall, Part::FrameLarge] {
        let size = part.art(Look::Normal).drawn_size();
        assert!(size.x <= 760.0 && size.y <= 620.0, "{part:?}: {size}");
    }
}

#[test]
fn the_pieces_of_squeezed_art_fill_the_picture() {
    for part in Part::all() {
        for look in part.looks() {
            let art = part.art(look);
            let pieces = art.pieces();
            let size = art.drawn_size();
            assert!(size.min_element() > 0.0, "{part:?}");
            if pieces.is_empty() {
                assert_eq!(size, art.size());
                continue;
            }
            let area = |rect: &Rect| rect.size().element_product();
            let covered: f32 = pieces.iter().map(|(_, to)| area(to)).sum();
            assert!((covered - area(&Rect::from_corners(Vec2::ZERO, size))).abs() < 0.5);
            let used: f32 = pieces.iter().map(|(from, _)| area(from)).sum();
            assert!(
                (used - art.size().element_product()).abs() < 0.5,
                "{part:?}"
            );
            // Only the part that stretches is squeezed.
            let [left, top, right, bottom] = art.insets;
            let whole = art.size();
            for (from, to) in pieces {
                if from.width() != to.width() {
                    assert!(
                        from.min.x >= left && from.max.x <= whole.x - right,
                        "{part:?}"
                    );
                }
                if from.height() != to.height() {
                    assert!(
                        from.min.y >= top && from.max.y <= whole.y - bottom,
                        "{part:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn thumbs_stay_on_their_track() {
    for at in [-1.0, 0.0, 0.5, 1.0, 3.0] {
        for shown in [0.0, 0.3, 1.0, 2.0] {
            let (top, height) = RetailScroll { at, shown }.thumb();
            assert!(top >= 0.0 && height > 0.0 && top + height <= 100.001);
        }
    }
}

// --- With the game ----------------------------------------------------------

fn game() -> Option<Arc<tor_vfs::Install>> {
    let root = tor_vfs::Install::find()?;
    Some(Arc::new(
        tor_vfs::Install::open(&root).expect("open the install"),
    ))
}

/// Whether SWTOR itself shows nothing in this state. A row of the ability list
/// is only its text until the pointer is over it.
fn may_be_blank(part: Part, face: Face) -> bool {
    let rests = face.disabled || face.pointer == PointerState::Up;
    match part {
        Part::ListRowWide | Part::SlotHover => rests,
        Part::SlotSelected => !face.selected,
        _ => false,
    }
}

#[test]
fn every_part_is_in_the_game() {
    let Some(install) = game() else {
        eprintln!("skipping: no SWTOR install");
        return;
    };
    let mut wrong = Vec::new();
    for group in GROUPS {
        let drawing = read_group(install.clone(), group, 1.0).expect("the movies");
        wrong.extend(drawing.missing);
        for part in Part::all() {
            for look in part.looks() {
                if part.art(look).group != group {
                    continue;
                }
                let Some(cells) = drawing.cells.get(&(part, look)) else {
                    wrong.push(format!("{part:?} {look:?} has no picture"));
                    continue;
                };
                for face in Face::ALL {
                    if cells[face.index()].blank && !may_be_blank(part, face) {
                        wrong.push(format!("{part:?} {look:?} is empty for {face:?}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Read a texture back from the graphics card, row by row from the top.
fn pixels(app: &mut App, image: Handle<Image>, size: UVec2) -> Vec<u8> {
    use bevy::render::gpu_readback::{Readback, ReadbackComplete};
    use std::sync::Mutex;

    let found: Arc<Mutex<Option<Vec<u8>>>> = Arc::default();
    let into = found.clone();
    let reader = app
        .world_mut()
        .spawn(Readback::texture(image))
        .observe(move |event: On<ReadbackComplete>| {
            *into.lock().unwrap() = Some(event.data.clone());
        })
        .id();
    for _ in 0..1000 {
        app.update();
        std::thread::sleep(std::time::Duration::from_millis(10));
        let Some(bytes) = found.lock().unwrap().take() else {
            continue;
        };
        app.world_mut().entity_mut(reader).despawn();
        // The graphics card pads each row to a multiple of 256 bytes.
        let row = size.x as usize * 4;
        let padded = bytes.len() / size.y as usize;
        return bytes
            .chunks_exact(padded)
            .flat_map(|line| line[..row].to_vec())
            .collect();
    }
    panic!("the texture was not read");
}

/// Draws both sheets and a board with every widget into the folder that
/// `RETAIL_UI_SHOTS` names, at scales 1 and 2. It needs the game and a graphics
/// driver.
#[test]
#[ignore = "draws pictures to look at"]
fn draws_the_sheets_and_every_widget() {
    use bevy::render::render_resource::{TextureFormat, TextureUsages};
    use bevy::ui::IsDefaultUiCamera;

    /// The longest wait for the sheets, in updates of 10 milliseconds.
    const PATIENCE: usize = 6000;

    let (Some(install), Ok(dir)) = (game(), std::env::var("RETAIL_UI_SHOTS")) else {
        eprintln!("skipping: no SWTOR install or no RETAIL_UI_SHOTS");
        return;
    };
    let mut empty = Vec::new();
    for scale in [1.0f32, 2.0] {
        let mut app = App::new();
        #[cfg(target_os = "linux")]
        crate::insert_dlss_project_id(&mut app);
        app.add_plugins(
            DefaultPlugins
                .set(bevy::window::WindowPlugin {
                    primary_window: None,
                    exit_condition: bevy::window::ExitCondition::DontExit,
                    ..default()
                })
                .set(bevy::render::RenderPlugin {
                    synchronous_pipeline_compilation: true,
                    ..default()
                })
                .disable::<bevy::winit::WinitPlugin>()
                .disable::<bevy::log::LogPlugin>(),
        )
        .insert_resource(viewer::SharedInstall(install.clone()))
        // The game and the launcher may both add it.
        .add_plugins(RetailUiPlugin)
        .add_plugins(RetailUiPlugin);
        app.finish();
        app.cleanup();

        let size = (SCREEN.as_vec2() * scale).as_uvec2();
        let mut image =
            Image::new_target_texture(size.x, size.y, TextureFormat::Rgba8UnormSrgb, None);
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let image = app.world_mut().resource_mut::<Assets<Image>>().add(image);
        app.world_mut().spawn((
            Camera2d,
            bevy::camera::RenderTarget::Image(image.clone().into()),
            IsDefaultUiCamera,
        ));
        let style = Style::new(scale, None, None);
        board(&mut app.world_mut().commands(), &style);
        app.world_mut().flush();

        let ready = |app: &App| {
            let sheets = app.world().resource::<RetailSheets>();
            sheets.settled() && GROUPS.iter().all(|group| sheets.sheet(*group).is_some())
        };
        for _ in 0..PATIENCE {
            if ready(&app) {
                break;
            }
            app.update();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(ready(&app), "the sheets were not drawn");
        for _ in 0..30 {
            app.update();
        }

        let save = |name: &str, rgba: &[u8], size: UVec2| {
            let path = format!("{dir}/{name}-{scale}.png");
            image::save_buffer(path, rgba, size.x, size.y, image::ColorType::Rgba8).expect("saved");
        };
        let rgba = pixels(&mut app, image, size);
        save("board", &rgba, size);
        for group in GROUPS {
            let sheets = app.world().resource::<RetailSheets>();
            let sheet = sheets.sheet(group).expect("the sheet");
            assert!(sheet.step >= scale, "{} at {scale}", sheet.step);
            let (picture, cells) = (sheet.image.clone(), sheet.cells.clone());
            let images = app.world().resource::<Assets<Image>>();
            let size = images.get(&picture).expect("the picture").size();
            let rgba = pixels(&mut app, picture, size);
            save(&format!("sheet-{group:?}"), &rgba, size);
            for ((part, look), cells) in cells {
                for (face, cell) in Face::ALL.into_iter().zip(cells) {
                    let (min, max) = (cell.rect.min.as_uvec2(), cell.rect.max.as_uvec2());
                    let seen = !cell.blank
                        && (min.y..max.y).any(|y| {
                            (min.x..max.x).any(|x| rgba[((y * size.x + x) * 4 + 3) as usize] > 0)
                        });
                    if !seen && !may_be_blank(part, face) {
                        empty.push(format!("{part:?} {look:?} {face:?} at scale {scale}"));
                    }
                }
            }
        }
    }
    assert!(empty.is_empty(), "these are empty:\n{}", empty.join("\n"));
}
