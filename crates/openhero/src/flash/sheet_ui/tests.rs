use super::*;
use crate::menu_focus::{
    Dir, MenuFocus, MenuFocusPlugin, MenuList, MenuTarget, MenuTargets, MenuWindows, Neighbour,
    OpenWindow, Reported, TargetKey,
};
use bevy::input::gamepad::{Gamepad, GamepadButton};
use flash_hud::panels::ItemEntry;

fn item(id: u32, slot: Option<u8>) -> ItemEntry {
    ItemEntry {
        id,
        equip_slot: slot,
        icon: format!("icon{id}"),
        ..Default::default()
    }
}

#[test]
fn both_windows_have_a_frame() {
    for id in IDS {
        let spec = frame_spec(id, Some([10.0, 20.0])).unwrap();
        assert_eq!(spec.title.is_empty(), id == CHARACTER_ID);
        assert!(spec.close_on_escape);
        assert_eq!(
            spec.anchor,
            super::super::window_frame::RustFrameAnchor::TopLeft(10.0, 20.0)
        );
    }
    assert!(frame_spec("openhero_wardrobe", None).is_none());
}

#[test]
fn an_icon_only_drops_where_it_fits() {
    use con::*;
    let bag = CON_DRAGGER_INVENTORY;
    let worn = CON_DRAGGER_PLAYER_EQUIPMENT;
    assert_eq!(target(bag, Some(Action::Bag(4))), Some((4, bag)));
    assert_eq!(target(bag, Some(Action::Gear(13))), Some((13, worn)));
    assert_eq!(target(worn, Some(Action::Gear(13))), None);
    assert_eq!(target(worn, Some(Action::Bag(2))), Some((2, bag)));
    assert_eq!(
        target(bag, Some(Action::OutfitSlot(7))),
        Some((7, CON_DRAGGER_PLAYER_OUTFIT))
    );
    for from in [CON_DRAGGER_ABILITY_PANEL, CON_DRAGGER_INVENTORY_QUEST] {
        assert_eq!(target(from, Some(Action::Bag(1))), None);
    }
    assert_eq!(target(bag, Some(Action::Details)), None);
}

/// The slot numbers the windows send are the ones the inventory takes.
#[test]
fn bag_slots_count_from_one_as_the_commands_do() {
    let mut inventory = PlayerInventory::default();
    inventory.bag = std::array::from_fn(|_| None);
    inventory.bag[0] = Some(item(7, Some(13)));
    assert_eq!(bag_item(&inventory, 1).map(|i| i.id), Some(7));
    assert!(bag_item(&inventory, 0).is_none());
    assert!(bag_item(&inventory, 100_000).is_none());
    assert!(inventory.move_bag_to_bag(1, 3));
    assert_eq!(bag_item(&inventory, 3).map(|i| i.id), Some(7));
    assert!(inventory.equip_from_bag(3, 13));
    assert_eq!(inventory.equipped[12].as_ref().map(|i| i.id), Some(7));
}

#[test]
fn details_name_the_attacks_of_the_class() {
    use data::Detail;
    let inputs = super::super::char_stats::Inputs {
        crit: 12.345,
        max_health: 12_345.0,
        ..Default::default()
    };
    let headings = |force| {
        data::details(&inputs, force)
            .into_iter()
            .filter_map(|d| match d {
                Detail::Heading(h) => Some(h),
                Detail::Row(..) => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(headings(true), ["MAIN", "MELEE", "FORCE", "DEFENSE"]);
    assert_eq!(headings(false), ["MAIN", "RANGED", "TECH", "DEFENSE"]);
    let rows = data::details(&inputs, true);
    assert!(rows.contains(&Detail::Row("Health:", "12,345".into())));
    assert!(rows.contains(&Detail::Row("Critical Chance:", "12.35%".into())));
}

fn install() -> Option<(
    std::sync::Arc<tor_vfs::Install>,
    std::sync::Arc<swtor_world::catalog::PrototypeCatalog>,
)> {
    let root = tor_vfs::Install::find()?;
    let install = std::sync::Arc::new(tor_vfs::Install::open(&root).ok()?);
    let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
    Some((install, std::sync::Arc::new(catalog)))
}

#[test]
#[ignore = "reads the game's archives"]
fn every_small_picture_is_in_the_install() {
    let (install, _) = install().expect("the game's archives");
    let cuts = viewer_hud::uiart::cut_sprites(&install, SPRITES);
    let names = SPRITES
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .count();
    assert_eq!(cuts.len(), names);
    for (name, cut) in cuts {
        assert!(cut.width >= 12 && cut.height >= 12, "{name}");
    }
    for slot in [
        "ear", "implant", "wrists", "relic", "feet", "legs", "waist", "hands", "chest", "head",
        "tactical",
    ] {
        let icon = format!("slot_{slot}");
        assert!(
            super::super::wardrobe_ui::load_icon(&install, &icon).is_some(),
            "{icon}"
        );
    }
}

/// Every discipline of the game through the reader the window uses.
#[test]
#[ignore = "reads the game's archives"]
fn every_discipline_has_a_whole_tree() {
    let (install, catalog) = install().expect("the game's archives");
    let bad = std::cell::RefCell::new(Vec::new());
    let mut read = 0;
    for (li, (class, _)) in input::options::LOADOUTS.iter().enumerate() {
        for chosen in input::options::DISCIPLINES[li] {
            let key = StylesKey {
                class: class.to_string(),
                chosen: *chosen,
                own: [None, None],
                second_unlocked: true,
                slots: [0; 8],
            };
            let started = Instant::now();
            let styles = loop {
                if let Some(styles) = data::read_styles(&install, &catalog, &key) {
                    break styles;
                }
                assert!(started.elapsed().as_secs() < 90, "the classes are not read");
                std::thread::sleep(Duration::from_millis(100));
            };
            let who = format!("{} {}", chosen.advanced, chosen.key);
            let tree = &styles.sheet.tree;
            assert!(!tree.is_empty(), "{who}");
            assert_eq!(styles.sheet.disciplines.len(), 3, "{who}");
            assert_eq!(
                styles.sheet.disciplines.iter().filter(|d| d.active).count(),
                1
            );
            assert!(tree.windows(2).all(|w| w[0].level > w[1].level), "{who}");
            let mut line = String::new();
            for (n, row) in tree.iter().enumerate() {
                let places = data::tree_places(&styles, n);
                let name = |id: u64| {
                    let a = styles.abilities.get(&id).cloned().unwrap_or_default();
                    if a.name.is_empty() || a.icon.is_empty() {
                        bad.borrow_mut()
                            .push(format!("{who} {} {id:x} {a:?}", row.level));
                    }
                    a.name
                };
                if !row.choices.is_empty() && row.choices.len() != 3 {
                    bad.borrow_mut()
                        .push(format!("{who} {} {:x?}", row.level, row.choices));
                }
                let of = |ids: &[u64]| -> Vec<String> {
                    let all = ids.iter().filter_map(|id| styles.abilities.get(id));
                    all.map(|a| format!("{}{}", if a.passive { "~" } else { "" }, a.name))
                        .collect()
                };
                let columns: Vec<String> = places
                    .columns
                    .iter()
                    .map(|c| c.map_or("-".into(), name))
                    .collect();
                line += &format!(
                    "\n  {} [{}] right {} own {:?}",
                    row.level,
                    columns.join(" | "),
                    places.right.map_or("-".into(), name),
                    of(&row.granted)
                );
            }
            if tree.len() > 14 {
                bad.borrow_mut()
                    .push(format!("{who} has {} rows", tree.len()));
            }
            // SWTOR's screenshot of this tree, read by its pictures.
            if chosen.key == "vigilance" {
                let row = |level: i64| {
                    let n = tree.iter().position(|r| r.level == level).unwrap();
                    let p = data::tree_places(&styles, n);
                    [p.columns[0], p.columns[1], p.columns[2], p.right]
                        .map(|id| id.map_or("", |id| styles.abilities[&id].name.as_str()))
                };
                assert_eq!(row(15), ["Shien Form", "", "Plasma Brand", "Combat Focus"]);
                assert_eq!(row(35), ["", "Overhead Slash", "", "Sundering Throw"]);
                assert_eq!(row(47), ["", "Whirling Blade", "", ""]);
                assert_eq!(row(60), ["", "Vigilant Thrust", "", "Force Rush"]);
                assert_eq!(row(68)[3], "Keening");
            }
            println!("{who}: {} rows{line}", tree.len());
            read += 1;
        }
    }
    assert!(read >= 24, "{read}");
    let bad = bad.into_inner();
    assert!(bad.is_empty(), "{} gaps\n{}", bad.len(), bad.join("\n"));
}

/// Two queries of one system that want the same data stop the game as it
/// starts.
#[test]
fn bevy_takes_the_system() {
    let mut world = World::new();
    let mut system = IntoSystem::into_system(update);
    system.initialize(&mut world);
}

/// A part of a drawn window.
struct Part {
    rect: Rect,
    action: Option<Action>,
    target: Option<MenuTarget>,
    list: Option<MenuList>,
    /// It is a piece of a line that ties a choice of the tree to an ability.
    link: bool,
}

/// Draws the window `state` describes under a new node.
fn draw_window(state: &mut SheetState, companion_active: bool) -> (World, Entity) {
    draw_window_at(state, companion_active, 1.0)
}

/// The same with `scale` pixels for each design unit.
fn draw_window_at(state: &mut SheetState, companion_active: bool, scale: f32) -> (World, Entity) {
    use flash_hud::panels::{CharacterSheetInfo, CurrencyEntry};
    let mut inventory = PlayerInventory::default();
    for slot in 0..inventory.equipped.len() {
        inventory.equipped[slot] = (slot % 2 == 0).then(|| item(100 + slot as u32, Some(1)));
    }
    inventory.bag[0] = Some(item(1, None));
    let mut outfits = Outfits::new(vec![0, 0, 100, 200], vec![5]);
    outfits.activate(1);
    let sheet = CharacterSheetInfo::default();
    let inputs = super::super::char_stats::Inputs::default();
    let money: Vec<CurrencyEntry> = (1..=12)
        .map(|id| CurrencyEntry {
            id,
            ..Default::default()
        })
        .collect();
    let mission_items: Vec<ItemEntry> = (50..59).map(|id| item(id, None)).collect();
    let bar: Vec<super::super::Slot> = (1..=15)
        .map(|id| super::super::Slot {
            id,
            ability: std::sync::Arc::new(flash_hud::game::Ability {
                name: format!("Ability {id}"),
                level: id,
                ..Default::default()
            }),
            ..Default::default()
        })
        .collect();
    let character = state.which == Which::Character;
    let mut world = World::new();
    let root = world.spawn_empty().id();
    let view = draw::View {
        state,
        sheet: &sheet,
        inputs: Some(&inputs),
        money: &money,
        mission_items: &mission_items,
        inventory: &inventory,
        outfits: &outfits,
        bar: &bar,
        room: None,
        credits: 1_234,
        cost: 0,
        level: 80,
        name: "Somebody",
        style: "Guardian",
        discipline: "Vigilance",
        class: "Jedi Knight",
        force: true,
        empire: false,
        standing: Some((
            super::super::alignment::Tiers::swtor().standing(50, 0),
            50,
            0,
        )),
        loadouts: Default::default(),
        companion: flash_hud::ext::companion::CompanionHudState {
            active: companion_active,
            ..Default::default()
        },
        vendor: false,
        pad: true,
        paint: Paint {
            scale,
            left: if character { 0.0 } else { layout::SIDE_LEFT },
            top: if character {
                layout::STRIP / scale
            } else {
                0.0
            },
            ..default()
        },
    };
    let before = view.fingerprint();
    assert_eq!(before, view.fingerprint());
    let _ = view.icons();
    world
        .commands()
        .entity(root)
        .with_children(|parent| view.draw(parent));
    world.flush();
    (world, root)
}

/// Draws the window `state` describes and gives every part's place in it.
fn drawn(state: &mut SheetState, companion_active: bool) -> Vec<Part> {
    let (world, root) = draw_window(state, companion_active);
    let px = |v: Val| match v {
        Val::Px(n) => n,
        other => panic!("a part is placed by {other:?}"),
    };
    let children: Vec<Entity> = world.get::<Children>(root).unwrap().iter().collect();
    children
        .into_iter()
        .map(|e| {
            let node = world.get::<Node>(e).unwrap();
            let min = Vec2::new(px(node.left), px(node.top));
            let size = Vec2::new(px(node.width), px(node.height));
            Part {
                rect: Rect::from_corners(min, min + size),
                action: world.get::<Action>(e).copied(),
                target: world.get::<MenuTarget>(e).cloned(),
                list: world.get::<MenuList>(e).cloned(),
                link: world.get::<draw::TreeLink>(e).is_some(),
            }
        })
        .collect()
}

/// A discipline of 14 rows: choices with an ability beside them, and in turn
/// a row with one new ability.
fn styles() -> (StylesKey, Styles) {
    let tree = |level, choices: &[u64], granted: &[u64]| super::super::discipline::TreeRow {
        level,
        choices: choices.to_vec(),
        granted: granted.to_vec(),
        picked: 1,
    };
    let style = |id: u64, active| super::super::discipline::StyleRow {
        id,
        name: format!("Style {id}"),
        active,
    };
    let sheet = super::super::discipline::StyleSheet {
        tree: (0..14)
            .rev()
            .map(|n| match n % 2 {
                0 => tree(15 + n, &[1, 2, 3], &[4]),
                _ => tree(15 + n, &[], &[5]),
            })
            .collect(),
        styles: vec![style(1, true), style(2, false)],
        offered: Vec::new(),
        disciplines: (1..=3)
            .map(|id| super::super::discipline::DisciplineRow {
                id,
                name: format!("Discipline {id}"),
                line: "Tank + Melee".into(),
                role: 3,
                active: id == 1,
            })
            .collect(),
    };
    let ability = |id: u64| data::TreeAbility {
        name: format!("{id}"),
        icon: "x".into(),
        passive: id == 4,
        ..Default::default()
    };
    let key = StylesKey {
        class: "jedi_knight".into(),
        chosen: input::options::DISCIPLINES[0][0],
        own: [None, None],
        second_unlocked: true,
        slots: [0; 8],
    };
    let abilities = (1..=5).map(|id| (id, ability(id))).collect();
    (key, Styles { sheet, abilities })
}

#[test]
fn every_page_draws_inside_the_window() {
    let mut pages = 0;
    for which in [Which::Character, Which::Inventory] {
        let character = which == Which::Character;
        let strip = if character { layout::STRIP } else { 0.0 };
        let window = Rect::from_corners(
            Vec2::ZERO,
            layout::design(character) + Vec2::new(0.0, strip),
        );
        for tab in [
            Tab::Gear,
            Tab::Outfitter,
            Tab::Styles,
            Tab::Loadouts,
            Tab::Companion,
        ] {
            for side in [Side::Bag, Side::Missions, Side::Currency] {
                for open in [false, true] {
                    let mut state = SheetState {
                        which,
                        tab,
                        side,
                        ability_list: open,
                        sort_menu: open,
                        details: open,
                        typing: if open {
                            Typing::Search
                        } else {
                            Typing::Outfit(1)
                        },
                        styles: Some(styles()),
                        ..Default::default()
                    };
                    let parts = drawn(&mut state, tab == Tab::Companion);
                    assert!(parts.len() > 10);
                    for Part { rect, action, .. } in &parts {
                        // Text boxes are wider than their text; what takes
                        // the mouse has to be in the window.
                        if action.is_some() {
                            assert!(
                                window.contains(rect.min) && window.contains(rect.max),
                                "{which:?} {tab:?} {side:?}: {action:?} at {rect:?}"
                            );
                        }
                    }
                    // No two slots share a place.
                    let slots: Vec<&Rect> = parts
                        .iter()
                        .filter(|p| {
                            matches!(
                                p.action,
                                Some(Action::Bag(_) | Action::Gear(_) | Action::OutfitSlot(_))
                            )
                        })
                        .map(|p| &p.rect)
                        .collect();
                    for (n, a) in slots.iter().enumerate() {
                        for b in &slots[n + 1..] {
                            assert!(a.intersect(**b).is_empty(), "{tab:?}: {a:?} {b:?}");
                        }
                    }
                    pages += 1;
                }
            }
        }
    }
    assert_eq!(pages, 60);
}

/// The strip for the tabs is drawn by the frame and does not grow with the
/// window. The tabs end on the lower edge of its dark inside, in every size of
/// the window.
#[test]
fn the_main_tabs_stand_on_the_edge_over_the_panel() {
    /// Where the strip begins in the frame, and how far down its art is dark.
    const STRIP_TOP: f32 = 32.0;
    const STRIP_DARK: f32 = 46.5;
    let floor = STRIP_TOP + STRIP_DARK - layout::STRIP_INSETS[1];
    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (3840.0, 2160.0)] {
        let stage = Vec2::new(w, h);
        let (size, _) = layout::frame_size(true, stage, 1.0.into());
        let [left, top, right, bottom] = layout::STRIP_INSETS;
        let inside = size - Vec2::new(left + right, top + layout::STRIP + bottom);
        let scale = (inside / layout::BODY).min_element();
        let mut state = SheetState::default();
        let (world, root) = draw_window_at(&mut state, true, scale);
        let mut tabs = 0;
        for child in world.get::<Children>(root).unwrap() {
            if !matches!(world.get::<Action>(*child), Some(Action::Tab(_)))
                || world.get::<Interaction>(*child).is_none()
            {
                continue;
            }
            let node = world.get::<Node>(*child).unwrap();
            let (Val::Px(top), Val::Px(height)) = (node.top, node.height) else {
                panic!("a tab is placed by {:?}", node.top);
            };
            assert!((top + height - floor).abs() < 0.01, "{top} + {height}");
            assert!((height - layout::TAB).abs() < 0.01);
            tabs += 1;
        }
        assert_eq!(tabs, 5);
    }
    // Between the strip's dark inside and the panel only the frame's edge shows.
    assert!((0.0..10.0).contains(&(layout::STRIP - floor)));
}

/// The small tabs stand on the card of the page they choose, and the chosen one
/// covers the card's edge.
#[test]
fn the_small_tabs_stand_on_their_card() {
    for (tab, count) in [(Tab::Gear, 3), (Tab::Styles, 2)] {
        let mut state = SheetState {
            tab,
            styles: Some(styles()),
            ..Default::default()
        };
        let parts = drawn(&mut state, false);
        let card = layout::STRIP + layout::SIDE_TABS;
        let on_card = |p: &&Part| {
            p.rect.min.x == layout::SIDE_LEFT && p.rect.min.y == card && p.action.is_none()
        };
        assert!(parts.iter().any(|p| on_card(&p)), "{tab:?} has no card");
        let mut ends: Vec<f32> = parts
            .iter()
            .filter(|p| matches!(p.action, Some(Action::Side(_) | Action::AbilityList(_))))
            .map(|p| p.rect.max.y - card)
            .collect();
        ends.sort_by(f32::total_cmp);
        assert_eq!(ends.len(), count);
        assert_eq!(ends.pop(), Some(layout::SIDE_TAB_JOIN));
        assert!(ends.iter().all(|end| *end == 0.0), "{ends:?}");
    }
}

/// The blue lines of the tree run from icon to icon and never over one.
#[test]
fn the_lines_of_the_tree_do_not_cross_an_icon() {
    let mut state = SheetState {
        tab: Tab::Styles,
        styles: Some(styles()),
        ..Default::default()
    };
    let parts = drawn(&mut state, false);
    let links: Vec<&Rect> = parts.iter().filter(|p| p.link).map(|p| &p.rect).collect();
    let icons: Vec<&Rect> = parts
        .iter()
        .filter(|p| {
            matches!(
                p.action,
                Some(Action::Choice { .. } | Action::TreeAbility(_))
            )
        })
        .map(|p| &p.rect)
        .collect();
    // The choices of level 23 are tied to the row below them.
    assert_eq!(links.len(), 7);
    assert!(icons.len() > 20);
    for link in &links {
        for icon in &icons {
            let both = link.intersect(**icon);
            let over = both.width() > 0.01 && both.height() > 0.01;
            assert!(!over, "{link:?} crosses {icon:?}");
        }
    }
}

/// The window finds out itself what the mouse is over and plays the sounds. A
/// control with a `Button` would play a second rollover sound.
#[test]
fn every_control_leaves_the_mouse_and_the_sounds_to_the_window() {
    for (name, mut state) in pages() {
        state.sort_menu = true;
        let (mut world, _) = draw_window(&mut state, state_has_companion(&name));
        let mut controls = world.query::<(&RetailControl, Has<Button>)>();
        let mut seen = 0;
        for (control, button) in controls.iter(&world) {
            assert!(control.pointer.is_some() && !button, "{name}");
            assert_eq!(control.sound, Default::default(), "{name}");
            seen += 1;
        }
        assert!(seen > 10, "{name}: {seen} controls");
    }
}

/// A click draws the window again. What the mouse is over begins lit.
#[test]
fn a_part_under_the_mouse_stays_lit_when_the_window_is_drawn_again() {
    let hot = Action::Side(Side::Currency);
    let mut state = SheetState {
        which: Which::Inventory,
        hot: Some((hot, PointerState::Down)),
        ..Default::default()
    };
    let (mut world, _) = draw_window(&mut state, false);
    let mut controls = world.query::<(&Action, &RetailControl)>();
    for (action, control) in controls.iter(&world) {
        let want = if *action == hot {
            PointerState::Down
        } else {
            PointerState::Up
        };
        assert_eq!(control.pointer, Some(want), "{action:?}");
    }
    // The mouse over nothing in particular must not light up what only blocks
    // it, such as the slots of the currencies.
    state.hot = Some((Action::Block, PointerState::Over));
    state.side = Side::Currency;
    let (mut world, _) = draw_window(&mut state, false);
    let mut controls = world.query::<&RetailControl>();
    for control in controls.iter(&world) {
        assert_eq!(control.pointer, Some(PointerState::Up));
    }
}

/// The open Sort By list stays over the bag and its rows do not overlap.
#[test]
fn the_rows_of_the_sort_list_stand_one_under_the_other() {
    let mut state = SheetState {
        which: Which::Inventory,
        sort_menu: true,
        ..Default::default()
    };
    let rows: Vec<Rect> = drawn(&mut state, false)
        .iter()
        .filter(|p| matches!(p.action, Some(Action::Sort(_))))
        .map(|p| p.rect)
        .collect();
    assert_eq!(rows.len(), 7);
    for pair in rows.windows(2) {
        assert!((pair[1].min.y - pair[0].max.y).abs() < 0.01);
    }
    assert!(rows[6].max.y < layout::BODY.y);
}

#[test]
fn a_quality_has_the_colour_of_the_shared_controls() {
    use super::super::retail_ui::{Quality, quality_colour};
    for (number, quality) in [
        (0, Quality::Standard),
        (1, Quality::Cheap),
        (2, Quality::Standard),
        (3, Quality::Premium),
        (4, Quality::Prototype),
        (5, Quality::Artifact),
        (6, Quality::Moddable),
        (7, Quality::Legendary),
    ] {
        assert_eq!(Quality::from_number(number), quality);
        assert_eq!(data::quality_colour(number), quality_colour(quality));
    }
}

// --- The menu focus ---------------------------------------------------------

/// Every page of the two windows, with what its name says about it.
fn pages() -> Vec<(String, SheetState)> {
    let tabs = [
        Tab::Gear,
        Tab::Outfitter,
        Tab::Styles,
        Tab::Loadouts,
        Tab::Companion,
    ];
    let mut out = Vec::new();
    for which in [Which::Character, Which::Inventory] {
        let character = which == Which::Character;
        for tab in &tabs[..if character { 5 } else { 1 }] {
            for side in [Side::Bag, Side::Missions, Side::Currency] {
                for open in [false, true] {
                    let state = SheetState {
                        which,
                        tab: *tab,
                        side,
                        ability_list: open,
                        details: open,
                        styles: Some(styles()),
                        loadout: 1,
                        ..Default::default()
                    };
                    out.push((format!("{which:?} {tab:?} {side:?} {open}"), state));
                }
            }
        }
    }
    out
}

/// A gamepad and the menu focus around the parts of one window.
struct Pad {
    app: App,
    pad: Entity,
    window: &'static str,
}

impl Pad {
    fn new(window: &'static str, parts: Vec<Reported>) -> Self {
        let mut app = App::new();
        app.init_resource::<bevy::input::mouse::AccumulatedMouseMotion>()
            .init_resource::<bevy::input::mouse::AccumulatedMouseScroll>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<Time<Real>>()
            .add_plugins(MenuFocusPlugin);
        let pad = app.world_mut().spawn(Gamepad::default()).id();
        let world = app.world_mut();
        world
            .resource_mut::<MenuWindows>()
            .open(OpenWindow::new(window));
        world.resource_mut::<MenuTargets>().report(window, parts);
        let mut pad = Self { app, pad, window };
        // The first press only wakes the focus. This button does nothing.
        pad.tap(GamepadButton::Select);
        pad
    }

    fn tap(&mut self, button: GamepadButton) {
        for down in [true, false] {
            let mut pad = self.app.world_mut().get_mut::<Gamepad>(self.pad).unwrap();
            let buttons = pad.digital_mut();
            buttons.clear();
            if down {
                buttons.press(button);
            } else {
                buttons.release(button);
            }
            self.app.update();
        }
        let mut pad = self.app.world_mut().get_mut::<Gamepad>(self.pad).unwrap();
        pad.digital_mut().clear();
    }

    fn at(&self) -> Option<TargetId> {
        let focus = self.app.world().resource::<MenuFocus>();
        focus.target().map(|t| t.id.clone())
    }

    /// Where a direction leads from a target.
    fn go(&mut self, id: &TargetId, dir: Dir) -> Option<TargetId> {
        self.app
            .world_mut()
            .resource_mut::<MenuFocus>()
            .go_to(TargetKey {
                window: self.window.into(),
                id: id.clone(),
            });
        self.tap(match dir {
            Dir::Up => GamepadButton::DPadUp,
            Dir::Down => GamepadButton::DPadDown,
            Dir::Left => GamepadButton::DPadLeft,
            Dir::Right => GamepadButton::DPadRight,
        });
        self.at()
    }
}

/// The parts of a page that belong to one window.
fn reported(parts: &[Part], window: &str) -> Vec<Reported> {
    parts
        .iter()
        .filter_map(|p| {
            let target = p.target.clone()?;
            (target.key.window == *window).then_some(Reported {
                target,
                rect: p.rect,
                clip: None,
            })
        })
        .collect()
}

#[test]
fn the_dpad_reaches_every_target_of_every_page() {
    for (name, mut state) in pages() {
        let window = state.which.id();
        let parts = reported(&drawn(&mut state, state_has_companion(&name)), window);
        let all: std::collections::HashSet<TargetId> = parts
            .iter()
            .filter(|p| !p.target.marks.ignored)
            .map(|p| p.target.key.id.clone())
            .collect();
        let firsts = parts.iter().filter(|p| p.target.marks.first).count();
        assert_eq!(firsts, 1, "{name}: the focus starts at {firsts} places");
        let mut pad = Pad::new(window, parts);
        let start = pad.at().expect("the focus starts somewhere");
        let mut seen = std::collections::HashSet::from([start.clone()]);
        let mut open = vec![start];
        while let Some(id) = open.pop() {
            for dir in Dir::ALL {
                if let Some(next) = pad.go(&id, dir)
                    && seen.insert(next.clone())
                {
                    open.push(next);
                }
            }
        }
        let missed: Vec<&TargetId> = all.difference(&seen).collect();
        assert!(missed.is_empty(), "{name}: {missed:?}");
    }
}

fn state_has_companion(name: &str) -> bool {
    name.contains("Companion")
}

#[test]
fn a_target_has_a_name_of_its_own_and_gets_its_own_click() {
    for (name, mut state) in pages() {
        let parts = drawn(&mut state, state_has_companion(&name));
        let mut seen = std::collections::HashSet::new();
        for (n, part) in parts.iter().enumerate() {
            let Some(target) = &part.target else { continue };
            assert!(seen.insert(target.key.clone()), "{name}: {:?}", target.key);
            // The highest part at the place of the pointer takes the click.
            let at = part.rect.min + part.rect.size() * target.aim;
            let hit = parts[n..]
                .iter()
                .rev()
                .find(|p| p.action.is_some() && p.rect.contains(at));
            if !target.marks.ignored && part.action.is_some() {
                assert_eq!(hit.unwrap().action, part.action, "{name}: {:?}", target.key);
            }
        }
    }
}

/// A text box stands for its row, so the pointer never presses it by mistake.
#[test]
fn a_name_being_typed_has_one_target() {
    for (tab, typing, box_id, row_id) in [
        (
            Tab::Outfitter,
            Typing::Outfit(1),
            "outfit_name/1",
            "outfit/1",
        ),
        (
            Tab::Loadouts,
            Typing::Loadout(1),
            "loadout_name/1",
            "loadout/1",
        ),
    ] {
        let mut state = SheetState {
            tab,
            typing,
            ..Default::default()
        };
        let parts = drawn(&mut state, false);
        let named = |id: &str| {
            parts
                .iter()
                .filter_map(|p| p.target.as_ref())
                .filter(|t| t.key.id.as_str() == id)
                .count()
        };
        // The test character may have no saved loadout to rename.
        if tab == Tab::Outfitter {
            assert_eq!(named(box_id), 1);
            assert_eq!(named(row_id), 0);
        }
        assert!(named(box_id) <= 1);
    }
}

#[test]
fn a_long_list_tells_that_it_goes_on() {
    let mut state = SheetState {
        which: Which::Inventory,
        side: Side::Currency,
        ..Default::default()
    };
    let mut ends = |first: usize| {
        state.first.insert(List::Currency, first);
        let parts = drawn(&mut state, false);
        let list = parts.iter().find_map(|p| p.list.clone()).unwrap();
        assert_eq!(List::named(&list.list), Some(List::Currency));
        let rows = parts.iter().filter_map(|p| p.target.as_ref());
        assert!(
            rows.into_iter()
                .any(|t| t.list.as_ref() == Some(&list.list))
        );
        (list.before, list.after)
    };
    assert_eq!(ends(0), (false, true));
    assert_eq!(ends(1), (true, true));
    assert_eq!(ends(3), (true, false));
}

#[test]
fn the_sort_list_is_a_window_of_its_own() {
    let mut state = SheetState {
        which: Which::Inventory,
        sort_menu: true,
        ..Default::default()
    };
    let parts = reported(&drawn(&mut state, false), focus::SORT_ID);
    assert_eq!(parts.len(), 7);
    assert!(parts[0].target.marks.first);
}

#[test]
fn the_tree_leads_to_the_closest_ability_of_the_next_row() {
    let row = |columns: [bool; 3], right: bool| data::TreePlaces {
        columns: columns.map(|c| c.then_some(1)),
        right: right.then_some(2),
    };
    let rows = [
        row([true, false, true], true),
        row([true; 3], false),
        row([false, true, false], true),
    ];
    let next = |place, dir| focus::tree_neighbour(&rows, place, dir);
    assert_eq!(next((0, 0), Dir::Right), Some((0, 2)));
    assert_eq!(next((0, 2), Dir::Right), Some((0, 3)));
    assert_eq!(next((0, 0), Dir::Left), None);
    assert_eq!(next((0, 0), Dir::Up), None);
    assert_eq!(next((1, 0), Dir::Down), Some((2, 1)));
    assert_eq!(next((1, 2), Dir::Down), Some((2, 1)));
    // The column on the right skips a row that has nothing there.
    assert_eq!(next((0, 3), Dir::Down), Some((2, 3)));
    assert_eq!(next((2, 3), Dir::Up), Some((0, 3)));
    let mut state = SheetState {
        tab: Tab::Styles,
        styles: Some(styles()),
        ..Default::default()
    };
    let targets: Vec<_> = drawn(&mut state, false)
        .into_iter()
        .filter_map(|p| p.target)
        .collect();
    let named = |id: &str| targets.iter().find(|t| t.key.id.as_str() == id);
    let below = &named("tree/0-1").unwrap().marks.down;
    assert_eq!(*below, Neighbour::To("tree/1-1".into()));
    assert!(named("tree/1-1").is_some());
}

#[test]
fn the_bumpers_and_triggers_turn_the_pages_and_stop_at_the_ends() {
    let mut state = SheetState::default();
    let turn = |state: &SheetState, act, companion| focus::turn(state, act, companion);
    use MenuAct::{Page, Tab as Bumper};
    assert_eq!(turn(&state, Bumper(-1), true), None);
    assert_eq!(
        turn(&state, Bumper(1), true),
        Some(Action::Tab(Tab::Outfitter))
    );
    assert_eq!(
        turn(&state, Page(1), true),
        Some(Action::Side(Side::Missions))
    );
    state.tab = Tab::Loadouts;
    assert_eq!(turn(&state, Bumper(1), false), None);
    assert_eq!(
        turn(&state, Bumper(1), true),
        Some(Action::Tab(Tab::Companion))
    );
    state.tab = Tab::Styles;
    assert_eq!(turn(&state, Page(1), true), Some(Action::AbilityList(true)));
    assert_eq!(turn(&state, Page(-1), true), None);
    state.which = Which::Inventory;
    assert_eq!(
        turn(&state, Bumper(1), true),
        Some(Action::Side(Side::Missions))
    );
}

#[test]
fn a_cancelled_drag_goes_back_and_the_gamepad_never_drops_on_the_world() {
    use focus::{Device, Landing, landing};
    let slot = |window: &str, id: &str| TargetKey {
        window: window.into(),
        id: id.into(),
    };
    let bar = slot(focus::QUICKBAR_ID, "bar/3");
    let bag = slot(INVENTORY_ID, "bag/3");
    for device in [Device::Target, Device::Free] {
        assert_eq!(landing(true, true, device, Some(&bar)), Landing::Back);
        // The other device took over while the icon was carried.
        assert_eq!(landing(false, false, device, Some(&bag)), Landing::Back);
    }
    let pad = |focus| landing(true, false, Device::Target, focus);
    assert_eq!(pad(Some(&bar)), Landing::Quickbar(3));
    assert_eq!(pad(Some(&bag)), Landing::Here { world: false });
    assert_eq!(pad(None), Landing::Here { world: false });
    assert_eq!(
        landing(true, false, Device::Free, Some(&bar)),
        Landing::Here { world: true }
    );
}

#[test]
fn options_offer_only_what_is_possible() {
    let mut inventory = PlayerInventory::default();
    inventory.bag = std::array::from_fn(|_| None);
    inventory.equipped = std::array::from_fn(|_| None);
    inventory.bag[0] = Some(item(101, Some(13)));
    inventory.bag[1] = Some(item(102, None));
    inventory.bag[2] = Some(item(103, Some(3)));
    inventory.equipped[12] = Some(item(104, Some(13)));
    // The other implant slot counts as the same place.
    inventory.equipped[1] = Some(item(105, Some(2)));
    let ability = |id: u32, is_passive| super::super::Slot {
        id,
        ability: std::sync::Arc::new(flash_hud::game::Ability {
            name: format!("Ability {id}"),
            is_passive,
            ..Default::default()
        }),
        ..Default::default()
    };
    let bar = [ability(1, false), ability(2, true), ability(3, false)];
    let labels = |id: &str, inventory: &PlayerInventory, vendor: bool| {
        focus::options_for(&id.into(), inventory, &bar, vendor)
            .into_iter()
            .map(|(label, _)| label.into_owned())
            .collect::<Vec<_>>()
    };
    let shown = |id: &str| labels(id, &inventory, false);
    assert_eq!(shown("bag/1"), ["Equip", "Compare", "Destroy"]);
    assert_eq!(shown("bag/2"), ["Destroy"]);
    assert_eq!(shown("bag/3"), ["Equip", "Compare", "Destroy"]);
    assert_eq!(labels("bag/2", &inventory, true), ["Sell", "Destroy"]);
    assert_eq!(shown("gear/13"), ["Take off", "Destroy"]);
    assert_eq!(shown("mission/7"), ["Destroy"]);
    assert_eq!(shown("ability/1"), ["Put on quickbar"]);
    for none in [
        "bag/4",
        "bag/0",
        "gear/1",
        "ability/2",
        "ability/9",
        "apply",
    ] {
        assert!(shown(none).is_empty(), "{none}");
    }
    let mut full = inventory.clone();
    for (n, slot) in full.bag.iter_mut().enumerate() {
        slot.get_or_insert_with(|| item(1000 + n as u32, None));
    }
    assert_eq!(labels("gear/13", &full, false), ["Destroy"]);
    // An ability goes to any slot but those that hold it.
    let slots: Vec<RowOption> = focus::quickbar_choices(1, &bar)
        .into_iter()
        .map(|(_, option)| option)
        .collect();
    let to = |slot| RowOption::QuickbarSlot { ability: 1, slot };
    assert_eq!(slots, [to(2), to(3)]);
}

#[test]
fn options_send_what_the_mouse_sends() {
    let sent = |option| focus::commands_of(&option);
    assert_eq!(
        sent(RowOption::Destroy {
            id: 9,
            from: con::CON_DRAGGER_INVENTORY
        }),
        [
            (
                "cmdDragIconBegin",
                vec![number(9u32), number(con::CON_DRAGGER_INVENTORY)]
            ),
            (
                "cmdDragIconEnd",
                vec![number(-1.0), number(con::CON_DRAGGER_DESTROY)]
            ),
        ]
    );
    assert_eq!(sent(RowOption::Use(9))[0].0, "cmdUseItem");
    assert!(sent(RowOption::Compare(9)).is_empty());
    assert!(sent(RowOption::PutOnQuickbar(9)).is_empty());
}

#[test]
fn a_tooltip_stays_clear_of_the_target_and_the_slots_beside_it() {
    let screen = Vec2::new(1000.0, 800.0);
    let size = Vec2::splat(50.0);
    for x in (0..=95).map(|n| n as f32 * 10.0) {
        for y in (0..=75).map(|n| n as f32 * 10.0) {
            let slot = Rect::from_corners(Vec2::new(x, y), Vec2::new(x, y) + size);
            let mut node = Node::default();
            kit::place_tip(&mut node, focus::tip_point(slot, screen), screen);
            let near = |from: Val, to: Val, low: f32, high: f32, screen: f32| match (from, to) {
                (Val::Px(start), Val::Auto) => start >= high - 1.0,
                (Val::Auto, Val::Px(end)) => screen - end <= low + 1.0,
                other => panic!("{other:?}"),
            };
            let middle = slot.center() == screen * 0.5;
            let over_middle = (slot.center() - screen * 0.5).abs().min_element() < 25.0;
            // Around the middle of the screen `place_tip` allows less.
            if middle || over_middle {
                continue;
            }
            assert!(near(
                node.left, node.right, slot.min.x, slot.max.x, screen.x
            ));
            assert!(near(
                node.top,
                node.bottom,
                slot.min.y,
                slot.max.y,
                screen.y
            ));
        }
    }
}
