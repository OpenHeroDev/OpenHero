use super::*;
use crate::flash::vendor::{
    BuybackEntry, VENDOR_BUYBACK_ID_BASE, VENDOR_OFFER_ID_BASE, VendorOffer,
};
use crate::menu_focus::{MenuList, MenuTarget, Reported};
use bevy::input::gamepad::{Gamepad, GamepadButton};
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::time::Real;
use flash_hud::panels::ItemEntry;

fn item(id: u32, name: &str, quality: u32) -> ItemEntry {
    ItemEntry {
        id,
        name: name.into(),
        icon: format!("icon_{id}"),
        quality,
        ..Default::default()
    }
}

fn offer(n: u32, name: &str, quality: u32, price: u32) -> VendorOffer {
    let id = VENDOR_OFFER_ID_BASE | n;
    VendorOffer {
        unique_id: n,
        ui_id: id,
        fqn: format!("itm.test.{n}"),
        item: item(id, name, quality),
        buy_price: price,
        currency_prices: Vec::new(),
        sell_value: 1,
        armor_type: String::new(),
    }
}

#[allow(clippy::field_reassign_with_default)]
fn trade(offers: Vec<VendorOffer>) -> VendorSession {
    let mut vendor = VendorSession::default();
    vendor.open = true;
    vendor.vendor_name = "Master Diona".into();
    vendor.can_repair = true;
    vendor.offers = offers;
    vendor
}

fn bar(names: &[(u32, &str, u32)]) -> Vec<Slot> {
    names
        .iter()
        .map(|(id, name, level)| Slot {
            id: *id,
            in_range: true,
            ability: std::sync::Arc::new(flash_hud::game::Ability {
                name: name.to_string(),
                level: *level,
                ..Default::default()
            }),
            ..Default::default()
        })
        .collect()
}

#[test]
fn every_window_has_a_frame_that_fits_the_stage() {
    for (win, title) in [
        (Win::Escape, "OPTIONS"),
        (Win::Abilities, "ABILITIES"),
        (Win::Vendor, "VENDOR"),
    ] {
        let spec = frame_spec(win.id()).expect("a frame");
        assert_eq!((spec.id.as_str(), spec.title.as_str()), (win.id(), title));
        assert!(custom_menus::is_builtin_custom_menu(win.id()));
        assert!(custom_menus::rust_frame_spec(win.id(), None).is_some());
        for stage in [
            Vec2::new(1280.0, 720.0),
            Vec2::new(1920.0, 1080.0),
            Vec2::new(2560.0, 1440.0),
            Vec2::new(3840.0, 2160.0),
        ] {
            for scale in [0.5, 1.0, 1.5, 2.0] {
                let (size, _) = layout::frame_size(win, stage, scale.into());
                assert!(size.x <= stage.x && size.y <= stage.y, "{win:?} on {stage}");
            }
        }
    }
    assert!(frame_spec("openhero_wardrobe").is_none());
}

#[test]
fn the_escape_menu_has_no_size_bar_and_the_other_windows_have_one() {
    let stage = Vec2::new(1280.0, 800.0);
    let saved = format!("{ABILITIES_ID} 80\n");
    let menu = input::options::Menu {
        window_sizes: input::window_sizes::WindowSizes::from_text(&saved),
        ..Default::default()
    };
    assert_eq!(menu.window_size(ESCAPE_ID), 1.0.into());
    assert_eq!(menu.window_size(ABILITIES_ID).now, 0.8);

    let mut frames = RustWindowFrames::default();
    for win in Win::ALL {
        frames.register(frame_spec(win.id()).expect("a frame"));
        frames.open(win.id(), stage);
        let wanted = menu.window_size(win.id());
        fit(&mut frames, win, win.title(), stage, wanted);
    }
    let with_bar: Vec<_> = frames.sizable().map(|w| w.id).collect();
    assert_eq!(with_bar, [ABILITIES_ID, VENDOR_ID]);

    // The menu still has the size of all windows, in the middle of the screen.
    let (size, _) = layout::frame_size(Win::Escape, stage, 1.0.into());
    let [left, top, right, bottom] = frames.outer_rect(ESCAPE_ID).expect("the menu");
    assert_eq!(Vec2::new(right - left, bottom - top), size);
    assert_eq!(Vec2::new(left + right, top + bottom), stage);
}

#[test]
fn vendor_rows_are_filtered_and_sorted_as_swtor_does() {
    let mut vendor = trade(vec![
        offer(1, "zeta", 1, 50),
        offer(2, "Alpha", 5, 900),
        offer(3, "Mid", 3, 200),
    ]);
    let inventory = PlayerInventory::default();
    let names = |vendor: &VendorSession, how| -> Vec<String> {
        vendor_rows(vendor, &inventory, (200, &Purse::default()), how)
            .into_iter()
            .map(|r| r.name)
            .collect()
    };
    assert_eq!(names(&vendor, (Page::Sale, 0, 0)), ["Alpha", "Mid", "zeta"]);
    assert_eq!(names(&vendor, (Page::Sale, 0, 1)), ["zeta", "Mid", "Alpha"]);
    assert_eq!(names(&vendor, (Page::Sale, 0, 2)), ["zeta", "Mid", "Alpha"]);
    // Exactly enough money is enough.
    assert_eq!(names(&vendor, (Page::Sale, 1, 0)), ["Mid", "zeta"]);

    vendor.buyback = ["Second", "First"]
        .iter()
        .map(|n| BuybackEntry {
            item: item(7, n, 1),
            record: None,
            price: 5,
            sell_value: 5,
            armor_type: String::new(),
        })
        .collect();
    let rows = vendor_rows(
        &vendor,
        &inventory,
        (0, &Purse::default()),
        (Page::Buyback, 0, 0),
    );
    // The id still says which entry it is once the rows are sorted.
    assert_eq!(rows[0].act, Act::Buyback(VENDOR_BUYBACK_ID_BASE | 1));
    assert_eq!(rows[1].act, Act::Buyback(VENDOR_BUYBACK_ID_BASE));
    assert!(!rows[0].affordable);
}

#[test]
fn abilities_are_searched_and_the_highest_level_comes_first() {
    let bar = bar(&[
        (1, "Strike", 1),
        (2, "Force Leap", 10),
        (0, "", 0),
        (1, "Strike", 1),
    ]);
    let ids = |search| -> Vec<u32> { found(&bar, search).iter().map(|s| s.id).collect() };
    assert_eq!(ids(""), [2, 1]);
    assert_eq!(ids(" LEAP "), [2]);
    assert!(ids("nothing").is_empty());
}

#[test]
fn passive_abilities_and_empty_rows_do_not_drag() {
    let mut slots = bar(&[(1, "Strike", 1), (2, "Focus", 2)]);
    std::sync::Arc::make_mut(&mut slots[1].ability).is_passive = true;
    let vendor = trade(vec![offer(1, "Vest", 1, 1)]);
    assert!(icon_of(Act::Ability(1), &vendor, &slots).is_some());
    assert!(icon_of(Act::Ability(2), &vendor, &slots).is_none());
    assert!(icon_of(Act::Offer(VENDOR_OFFER_ID_BASE | 1), &vendor, &slots).is_some());
    assert!(icon_of(Act::Offer(VENDOR_OFFER_ID_BASE | 9), &vendor, &slots).is_none());
    assert!(icon_of(Act::Block, &vendor, &slots).is_none());
}

#[test]
fn bevy_takes_the_system() {
    let mut world = World::new();
    let mut system = IntoSystem::into_system(update);
    system.initialize(&mut world);
}

/// Draws a window and gives every part's place in it.
fn drawn(
    win: Win,
    state: &WindowsState,
    vendor: &VendorSession,
    slots: &[Slot],
) -> Vec<(Rect, Option<Act>)> {
    let inventory = PlayerInventory::default();
    let (world, nodes) = drawn_nodes(win, state, vendor, slots, &inventory);
    nodes
        .into_iter()
        .map(|(e, at)| (at, world.get::<Part>(e).map(|p| p.1)))
        .collect()
}

/// Draws a window into a world of its own, and gives its nodes with their
/// places in design units.
fn drawn_nodes(
    win: Win,
    state: &WindowsState,
    vendor: &VendorSession,
    slots: &[Slot],
    inventory: &PlayerInventory,
) -> (World, Vec<(Entity, Rect)>) {
    let abilities = found(slots, &state.search);
    let rows = vendor_rows(
        vendor,
        inventory,
        (500, &Purse::default()),
        (state.page, state.filter, state.sort),
    );
    let waits = HashMap::from([(1, 5)]);
    let view = draw::View {
        state,
        abilities: &abilities,
        waits: &waits,
        style: "Guardian",
        rows: &rows,
        vendor,
        inventory,
        credits: 500,
        lit: None,
        held: None,
        paint: Paint {
            scale: 1.0,
            ..default()
        },
    };
    assert_eq!(view.fingerprint(win), view.fingerprint(win));
    let mut world = World::new();
    let root = world.spawn_empty().id();
    world
        .commands()
        .entity(root)
        .with_children(|parent| view.draw(win, parent));
    world.flush();
    let px = |v: Val| match v {
        Val::Px(n) => n,
        other => panic!("a part is placed by {other:?}"),
    };
    let children: Vec<Entity> = world.get::<Children>(root).unwrap().iter().collect();
    let nodes = children
        .into_iter()
        .map(|e| {
            let node = world.get::<Node>(e).unwrap();
            let min = Vec2::new(px(node.left), px(node.top));
            let size = Vec2::new(px(node.width), px(node.height));
            (e, Rect::from_corners(min, min + size))
        })
        .collect();
    (world, nodes)
}

#[test]
fn every_page_draws_inside_its_window() {
    let offers = (1..=24)
        .map(|n| offer(n, "Thing", n % 7, n * 100))
        .collect();
    let mut vendor = trade(offers);
    vendor.buyback = vec![BuybackEntry {
        item: item(7, "Old Vest", 1),
        record: None,
        price: 5,
        sell_value: 5,
        armor_type: String::new(),
    }];
    let names: Vec<(u32, &str, u32)> = (1..=30).map(|n| (n, "Strike", n)).collect();
    let slots = bar(&names);
    let mut states = vec![(Win::Escape, WindowsState::default())];
    for pull in [None, Some(Pull::Category)] {
        let state = WindowsState { pull, ..default() };
        states.push((Win::Abilities, state));
    }
    for page in [Page::Sale, Page::Buyback, Page::Repair] {
        for pull in [None, Some(Pull::Filter), Some(Pull::Sort)] {
            let state = WindowsState {
                page,
                pull,
                ..default()
            };
            states.push((Win::Vendor, state));
        }
    }
    for (win, state) in &states {
        let inside = Rect::from_corners(Vec2::ZERO, layout::design(*win));
        let parts = drawn(*win, state, &vendor, &slots);
        for (at, act) in &parts {
            // Text boxes are taller than their text.
            if act.is_some() {
                assert!(
                    inside.contains(at.min) && inside.contains(at.max),
                    "{win:?} {act:?} {at:?}"
                );
            }
        }
        // Buttons do not lie on each other, but for an open list.
        let buttons: Vec<_> = parts
            .iter()
            .filter(|(_, a)| {
                matches!(
                    a,
                    Some(Act::Menu(_) | Act::Page(_) | Act::Open(_) | Act::Track)
                )
            })
            .collect();
        for (i, (a, _)) in buttons.iter().enumerate() {
            for (b, _) in &buttons[i + 1..] {
                assert!(a.intersect(*b).is_empty(), "{win:?} {a:?} {b:?}");
            }
        }
    }
    let menu = drawn(Win::Escape, &states[0].1, &vendor, &slots);
    let works = |p: &(Rect, Option<Act>)| matches!(p.1, Some(Act::Menu(_)));
    // All but the latest update and the tutorials, which have nothing to show.
    assert_eq!(menu.iter().filter(|p| works(p)).count(), MENU.len() - 2);
}

#[test]
fn a_vendors_page_fills_the_frame_evenly() {
    const PADDING: f32 = 8.0;
    let (x, y, w, h) = layout::VENDOR_FRAME;
    let frame = Rect::new(x, y, x + w, y + h);
    let inner = frame.inflate(-PADDING);
    let bar = layout::SCROLL_BAR.0.natural_size().x;
    assert_eq!(layout::VENDOR_SCROLL + bar, inner.max.x);
    for back in [false, true] {
        let (slot, panel) = layout::vendor_row(back);
        let slot = Vec2::new(slot, slot + 50.0);
        let panel = Vec2::new(panel, panel + layout::VENDOR_PANEL.x);
        assert!(slot.y <= panel.x || panel.y <= slot.x, "{slot} {panel}");
        // The row begins at the padding and ends that far before the bar.
        assert_eq!(slot.x.min(panel.x), inner.min.x);
        assert_eq!(slot.y.max(panel.y), layout::VENDOR_SCROLL - PADDING);
    }
    // The pulldowns fill the line over the rows.
    for line in [&layout::SALE_PULLDOWNS[..], &layout::OTHER_PULLDOWNS[..]] {
        let (first, last) = (line[0], line[line.len() - 1]);
        assert_eq!((first.0, last.0 + last.2), (inner.min.x, inner.max.x));
        assert!(line.iter().all(|place| place.1 == inner.min.y));
    }
    let top = layout::VENDOR_TOP + 3.0;
    assert_eq!(top, inner.min.y + layout::PULLDOWN + PADDING);
    let rows = layout::VENDOR_PITCH * (layout::VENDOR_ROWS - 1) as f32;
    assert_eq!(top + rows + layout::VENDOR_PANEL.y, inner.max.y);
}

#[test]
fn a_vendors_tabs_stand_on_the_frame_and_the_margins_are_equal() {
    const MARGIN: f32 = 10.0;
    let design = layout::design(Win::Vendor);
    let (x, y, w, h) = layout::VENDOR_FRAME;
    let (left, top, wide, tall) = layout::VENDOR_TAB;
    assert_eq!(top + tall, y);
    assert!(left >= x && left + 2.0 * layout::VENDOR_TAB_PITCH + wide <= x + w);
    let (money, under, width, height) = layout::VENDOR_MONEY;
    assert_eq!([x, top], [MARGIN; 2]);
    assert_eq!([design.x - x - w, design.y - under - height], [MARGIN; 2]);
    assert_eq!(money + width, x + w);
    assert_eq!(layout::VENDOR_STRIP, y + h + MARGIN);
}

/// The room around the buttons is that of SWTOR's menu on every screen. The
/// art of the frame keeps its size while the buttons grow.
#[test]
fn the_escape_menu_keeps_its_margins_on_a_large_screen() {
    for stage in [Vec2::new(1920.0, 1080.0), Vec2::new(3840.0, 2160.0)] {
        let (size, range) = layout::frame_size(Win::Escape, stage, 1.0.into());
        let [left, top, right, bottom] = crate::flash::docks::insets(ESCAPE_ID);
        let place = [
            left / stage.x,
            top / stage.y,
            (size.x - right) / stage.x,
            (size.y - bottom) / stage.y,
        ];
        let [x0, y0, x1, y1] = layout::inside(Win::Escape, place, stage);
        let inside = Vec2::new(x1 - x0, y1 - y0) * stage;
        let scale = (inside / layout::design(Win::Escape)).min_element();
        // The frame has whole pixels.
        assert!((scale - range.pixels()).abs() < 0.01, "{stage}: {scale}");
    }
}

#[test]
fn the_list_of_an_open_pulldown_lies_over_the_rows() {
    let names: Vec<(u32, &str, u32)> = (1..=30).map(|n| (n, "Strike", n)).collect();
    let vendor = busy_vendor(24);
    for (win, state) in all_states() {
        let Some(pull) = state.pull else { continue };
        let parts = drawn(win, &state, &vendor, &bar(&names));
        let entry = |act: &Option<Act>| match act {
            Some(Act::Pick(of, _)) => *of == pull,
            Some(Act::Missing(name)) => OTHER_GROUPS.contains(name),
            _ => false,
        };
        let first = parts.iter().position(|(_, act)| entry(act));
        let first = first.expect("an entry");
        // Nothing of the window is drawn after the list begins.
        assert!(parts[first..].iter().all(|(_, act)| entry(act)));
        let list = parts[first - 1].0;
        assert_eq!(parts[first - 1].1, Some(Act::Block));
        for (at, _) in &parts[first..] {
            assert!(list.contains(at.min) && list.contains(at.max), "{at:?}");
        }
    }
}

#[test]
fn a_part_lights_up_under_the_pointer_and_goes_down_when_held() {
    use PointerState::{Down, Over, Up};
    let part = |act| Part(Win::Vendor, act);
    let (buy, other) = (part(Act::Offer(1)), part(Act::Offer(2)));
    assert_eq!(pointer_on(buy, None, None), Up);
    assert_eq!(pointer_on(buy, Some(buy), None), Over);
    assert_eq!(pointer_on(buy, Some(other), None), Up);
    assert_eq!(pointer_on(buy, Some(buy), Some(buy)), Down);
    // The pointer left it with the button down, and the next part stays dark.
    assert_eq!(pointer_on(buy, Some(other), Some(buy)), Up);
    assert_eq!(pointer_on(other, Some(other), Some(buy)), Up);
    // The bar follows a pointer that slips off it.
    let track = part(Act::Track);
    assert_eq!(pointer_on(track, None, Some(track)), Down);
    // What does nothing never lights up, and it is the same part everywhere.
    let block = part(Act::Block);
    assert_eq!(pointer_on(block, Some(block), Some(block)), Up);
}

/// Every control has its state from the start, and no `Interaction` of its
/// own, which would play the sounds a second time.
#[test]
fn the_controls_begin_with_the_state_they_are_in() {
    let names: Vec<(u32, &str, u32)> = (1..=30).map(|n| (n, "Strike", n)).collect();
    let (slots, vendor) = (bar(&names), busy_vendor(24));
    for (win, state) in all_states() {
        let inventory = worn_out();
        let (mut world, nodes) = drawn_nodes(win, &state, &vendor, &slots, &inventory);
        for (entity, _) in &nodes {
            let Some(Part(_, act)) = world.get::<Part>(*entity).copied() else {
                continue;
            };
            let Some(control) = world.get::<RetailControl>(*entity) else {
                // Only the box behind the list of a pulldown has none.
                assert_eq!(act, Act::Block, "{win:?}");
                continue;
            };
            assert_eq!(control.pointer, Some(PointerState::Up), "{win:?} {act:?}");
            let works = !matches!(act, Act::Block | Act::Missing(_));
            assert_eq!(control.disabled, !works, "{win:?} {act:?}");
            if let Act::Page(page) = act {
                assert_eq!(control.selected, page == state.page);
            }
            if let Act::Open(pull) = act {
                assert_eq!(control.selected, state.pull == Some(pull));
            }
        }
        let mut live = world.query::<&Interaction>();
        assert_eq!(live.iter(&world).count(), 0, "{win:?}");
    }
}

/// Three vendors of the game, from their records to the window's rows.
#[test]
#[ignore = "needs the SWTOR install"]
fn real_vendors_fill_the_window() {
    let root = tor_vfs::Install::find().expect("no SWTOR install found");
    let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
    for name in [
        "vendor_medium_armor",
        "vendor_weapons",
        "vendor_general_goods",
    ] {
        let fqn = format!("npc.location.tython.vendor.the_gnarls.{name}");
        let fields = catalog.fields_by_name(&install, &fqn).expect("a vendor");
        let npc = fmt_swtor::gom::known::Npc::from_fields(&fields);
        let stock = crate::flash::vendor::resolve_stock_for_packages(
            &install,
            &catalog,
            &npc.vendor_packages,
            1,
        );
        let vendor = trade(stock);
        let inventory = PlayerInventory::default();
        let rows = vendor_rows(
            &vendor,
            &inventory,
            (300, &Purse::default()),
            (Page::Sale, 0, 0),
        );
        assert!(!rows.is_empty(), "{fqn}");
        for r in &rows {
            assert!(!r.name.is_empty() && r.price > 0, "{r:?}");
            let icon = crate::flash::wardrobe_ui::load_icon(&install, &r.icon);
            assert!(icon.is_some(), "{} has no icon {}", r.name, r.icon);
            assert!(draw::tip(r.act, &[], &vendor, &inventory).is_some());
        }
        println!("{fqn}: {} rows, first {:?}", rows.len(), rows[0]);
        let state = WindowsState::default();
        assert!(!drawn(Win::Vendor, &state, &vendor, &[]).is_empty());
    }
}

/// The shared menu focus with a gamepad, and the windows as they are drawn.
struct Pad {
    app: App,
    pad: Entity,
    /// The targets shown last, with their windows.
    shown: Vec<TargetKey>,
}

impl Pad {
    fn new() -> Self {
        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<AccumulatedMouseMotion>()
            .init_resource::<AccumulatedMouseScroll>()
            .init_resource::<ButtonInput<MouseButton>>()
            .add_plugins(crate::menu_focus::MenuFocusPlugin);
        let pad = app.world_mut().spawn(Gamepad::default()).id();
        Self {
            app,
            pad,
            shown: Vec::new(),
        }
    }

    /// Opens the window, and its pulldown if one is down, and reports what
    /// the real drawing code makes targets.
    fn show(
        &mut self,
        win: Win,
        state: &WindowsState,
        vendor: &VendorSession,
        slots: &[Slot],
        inventory: &PlayerInventory,
    ) {
        let (drawn, nodes) = drawn_nodes(win, state, vendor, slots, inventory);
        let world = self.app.world_mut();
        let mut windows = world.resource_mut::<MenuWindows>();
        windows.open(OpenWindow::new(win.id()));
        for pull in Pull::ALL {
            if state.pull == Some(pull) {
                windows.open(OpenWindow::new(pull.window_id()).layer(Layer::List));
            } else {
                windows.close(pull.window_id());
            }
        }
        let mut parts: HashMap<String, Vec<Reported>> = HashMap::new();
        let mut lists = Vec::new();
        self.shown.clear();
        for (entity, rect) in nodes {
            lists.extend(drawn.get::<MenuList>(entity).cloned());
            if let Some(target) = drawn.get::<MenuTarget>(entity) {
                self.shown.push(target.key.clone());
                let window = target.key.window.as_str().to_string();
                parts.entry(window).or_default().push(Reported {
                    target: target.clone(),
                    rect,
                    clip: None,
                });
            }
        }
        let mut targets = world.resource_mut::<MenuTargets>();
        let traits = WindowTraits {
            page: (win == Win::Vendor).then(|| state.page.name().into()),
            ..default()
        };
        targets.set_traits(win.id(), traits);
        targets.report_lists(win.id(), lists);
        for (window, parts) in parts {
            targets.report(window.as_str(), parts);
        }
    }

    fn frame(&mut self, down: Option<GamepadButton>, up: Option<GamepadButton>) {
        let world = self.app.world_mut();
        let mut pad = world.get_mut::<Gamepad>(self.pad).unwrap();
        let buttons = pad.digital_mut();
        buttons.clear();
        if let Some(button) = down {
            buttons.press(button);
        }
        if let Some(button) = up {
            buttons.release(button);
        }
        world
            .resource_mut::<Time<Real>>()
            .advance_by(Duration::from_millis(16));
        self.app.update();
    }

    fn idle(&mut self) {
        for _ in 0..5 {
            self.frame(None, None);
        }
    }

    fn tap(&mut self, button: GamepadButton) {
        self.frame(Some(button), None);
        self.frame(None, Some(button));
        self.idle();
    }

    fn at(&self) -> TargetKey {
        let focus = self.app.world().resource::<MenuFocus>();
        focus.target().expect("a target").clone()
    }

    fn go_to(&mut self, key: &TargetKey) {
        self.app
            .world_mut()
            .resource_mut::<MenuFocus>()
            .go_to(key.clone());
        self.idle();
        assert_eq!(self.at(), *key);
    }
}

const DPAD: [GamepadButton; 4] = [
    GamepadButton::DPadUp,
    GamepadButton::DPadDown,
    GamepadButton::DPadLeft,
    GamepadButton::DPadRight,
];

fn sold(id: u32, name: &str) -> BuybackEntry {
    BuybackEntry {
        item: item(id, name, 1),
        record: None,
        price: 5,
        sell_value: 5,
        armor_type: String::new(),
    }
}

/// Gear with damage, so that the repair page has rows.
fn worn_out() -> PlayerInventory {
    use crate::flash::inventory_ui::{SLOT_CHEST, SLOT_MAIN_HAND};
    let mut inventory = PlayerInventory::default();
    for (id, slot) in [(9001, SLOT_CHEST), (9002, SLOT_MAIN_HAND)] {
        inventory.equipped[slot as usize - 1] = Some(ItemEntry {
            item_rating: 20,
            equip_slot: Some(slot),
            ..item(id, "Worn Gear", 3)
        });
    }
    inventory.damage_equipped_on_defeat(10);
    inventory
}

/// Every window with every page, and every pulldown open and closed.
fn all_states() -> Vec<(Win, WindowsState)> {
    let mut states = vec![(Win::Escape, WindowsState::default())];
    for pull in [None, Some(Pull::Category)] {
        states.push((Win::Abilities, WindowsState { pull, ..default() }));
    }
    for page in [Page::Sale, Page::Buyback, Page::Repair] {
        for pull in [None, Some(Pull::Filter), Some(Pull::Sort)] {
            let state = WindowsState {
                page,
                pull,
                ..default()
            };
            states.push((Win::Vendor, state));
        }
    }
    states
}

fn busy_vendor(offers: u32) -> VendorSession {
    let mut vendor = trade((1..=offers).map(|n| offer(n, "Thing", 1, n)).collect());
    // The same number twice must still give two names.
    vendor.buyback = vec![sold(7, "Old Vest"), sold(8, "Boots"), sold(7, "Old Vest")];
    vendor
}

#[test]
fn the_dpad_reaches_every_part_of_every_page() {
    let names: Vec<(u32, &str, u32)> = (1..=30).map(|n| (n, "Strike", n)).collect();
    let slots = bar(&names);
    let inventory = worn_out();
    for (rows, slots) in [(24, &slots[..]), (3, &slots[..2]), (0, &[][..])] {
        let vendor = busy_vendor(rows);
        for (win, state) in all_states() {
            let mut pad = Pad::new();
            pad.show(win, &state, &vendor, slots, &inventory);
            let unique: std::collections::HashSet<_> = pad.shown.iter().cloned().collect();
            assert_eq!(unique.len(), pad.shown.len(), "{win:?} {:?}", pad.shown);
            pad.tap(GamepadButton::DPadUp);

            // An open pulldown keeps the focus inside.
            let window = state.pull.map_or(win.id(), Pull::window_id);
            let start = pad.at();
            assert_eq!(start.window, window);
            let mut seen = std::collections::HashSet::new();
            let mut open = vec![start];
            while let Some(key) = open.pop() {
                if !seen.insert(key.clone()) {
                    continue;
                }
                for button in DPAD {
                    pad.go_to(&key);
                    pad.tap(button);
                    open.push(pad.at());
                }
            }
            let all = pad.shown.iter().filter(|k| k.window == window).count();
            assert_eq!(seen.len(), all, "{win:?} {:?} {:?}", state.page, state.pull);
        }
    }
}

#[test]
fn the_dpad_goes_through_a_long_list_to_its_end() {
    let names: Vec<(u32, &str, u32)> = (1..=30).map(|n| (n, "Strike", n)).collect();
    let slots = bar(&names);
    let vendor = busy_vendor(0);
    let inventory = PlayerInventory::default();
    let mut state = WindowsState::default();
    let last = slots.len() - layout::ABILITY_ROWS;
    state.first.insert(Win::Abilities, (0, last));
    let mut pad = Pad::new();
    pad.show(Win::Abilities, &state, &vendor, &slots, &inventory);
    // The first press only shows the focus.
    pad.tap(GamepadButton::DPadUp);
    // The highest level comes first.
    assert_eq!(pad.at().id, TargetId::of("abilities", 30));
    let mut scrolls = pad
        .app
        .world()
        .resource::<Messages<MenuScroll>>()
        .get_cursor();
    for _ in 1..slots.len() {
        pad.frame(Some(GamepadButton::DPadDown), None);
        let messages = pad.app.world().resource::<Messages<MenuScroll>>();
        let asked: Vec<MenuScroll> = scrolls.read(messages).cloned().collect();
        for scroll in asked {
            let ScrollBy::Row { dir, .. } = scroll.by else {
                panic!("{scroll:?}");
            };
            assert!(state.scroll(Win::Abilities, i64::from(dir.sign())));
            pad.show(Win::Abilities, &state, &vendor, &slots, &inventory);
        }
        pad.frame(None, Some(GamepadButton::DPadDown));
        pad.idle();
    }
    assert_eq!(pad.at().id, TargetId::of("abilities", 1));
    assert_eq!(state.first[&Win::Abilities], (last, last));
}

#[test]
fn a_purchase_keeps_the_focus_on_the_row_or_the_next_one() {
    let inventory = PlayerInventory::default();
    let mut vendor = trade(vec![offer(1, "Alpha", 1, 5), offer(2, "Beta", 1, 5)]);
    vendor.buyback = vec![sold(21, "Alpha"), sold(23, "Gamma"), sold(22, "Beta")];
    let mut state = WindowsState::default();
    let mut pad = Pad::new();
    pad.show(Win::Vendor, &state, &vendor, &[], &inventory);
    pad.tap(GamepadButton::DPadUp);
    let key = |list: &str, id: u32| TargetKey {
        window: VENDOR_ID.into(),
        id: TargetId::of(list, id),
    };
    // An offer stays after it is bought.
    let beta = key("offers", VENDOR_OFFER_ID_BASE | 2);
    pad.go_to(&beta);
    pad.show(Win::Vendor, &state, &vendor, &[], &inventory);
    pad.idle();
    assert_eq!(pad.at(), beta);

    state.page = Page::Buyback;
    pad.show(Win::Vendor, &state, &vendor, &[], &inventory);
    pad.idle();
    assert_eq!(pad.at(), key("buyback", 21));
    // The next row takes the place of the one bought back.
    vendor.buyback.remove(0);
    pad.show(Win::Vendor, &state, &vendor, &[], &inventory);
    pad.idle();
    assert_eq!(pad.at(), key("buyback", 22));
    // A sale from the bag puts a row before it, and the focus stays.
    vendor.buyback.insert(0, sold(30, "Aardvark"));
    pad.show(Win::Vendor, &state, &vendor, &[], &inventory);
    pad.idle();
    assert_eq!(pad.at(), key("buyback", 22));
    // With no row left, it is on another part of the window.
    vendor.buyback.clear();
    pad.show(Win::Vendor, &state, &vendor, &[], &inventory);
    pad.idle();
    assert!(pad.shown.contains(&pad.at()));
}

#[test]
fn the_escape_menu_always_opens_on_a_harmless_entry() {
    let (state, vendor) = (WindowsState::default(), trade(Vec::new()));
    let inventory = PlayerInventory::default();
    let start = targets::escape_start();
    let mut pad = Pad::new();
    pad.show(Win::Escape, &state, &vendor, &[], &inventory);
    pad.tap(GamepadButton::DPadUp);
    assert_eq!(pad.at(), start);
    pad.go_to(&TargetKey {
        window: ESCAPE_ID.into(),
        id: TargetId::of("menu", Entry::Quit.name()),
    });
    let world = pad.app.world_mut();
    world.resource_mut::<MenuWindows>().close(ESCAPE_ID);
    pad.idle();
    // What `update` does when the menu opens again.
    let world = pad.app.world_mut();
    world.resource_mut::<MenuFocus>().go_to(start.clone());
    pad.show(Win::Escape, &state, &vendor, &[], &inventory);
    pad.idle();
    assert_eq!(pad.at(), start);
}

#[test]
fn a_drop_goes_to_the_bag_or_the_quickbar_and_nowhere_else() {
    let (sale, back, strike) = (Act::Offer(1), Act::Buyback(1), Act::Ability(1));
    assert_eq!(dropped(sale, Some(4), None, false), Drop::Bag(4));
    assert_eq!(dropped(back, Some(4), None, true), Drop::Bag(4));
    assert_eq!(dropped(sale, None, Some(2), true), Drop::Nowhere);
    assert_eq!(dropped(strike, None, Some(2), false), Drop::Quickbar(2));
    assert_eq!(dropped(strike, None, None, true), Drop::Hud);
    assert_eq!(dropped(strike, Some(4), None, false), Drop::Nowhere);
    // The windows themselves, and so the place where it began.
    assert_eq!(dropped(sale, None, None, false), Drop::Nowhere);
    assert_eq!(dropped(strike, None, None, false), Drop::Nowhere);
}

#[test]
fn the_pages_end_at_both_sides() {
    assert_eq!(Page::Sale.beside(1, false), Some(Page::Buyback));
    assert_eq!(Page::Buyback.beside(1, false), None);
    assert_eq!(Page::Buyback.beside(1, true), Some(Page::Repair));
    assert_eq!(Page::Repair.beside(1, true), None);
    assert_eq!(Page::Repair.beside(-1, true), Some(Page::Buyback));
    assert_eq!(Page::Sale.beside(-1, true), None);
}

#[test]
fn a_pulldown_is_named_after_its_window() {
    for pull in Pull::ALL {
        let start = format!("{}/", pull.win().id());
        assert!(pull.window_id().starts_with(&start), "{pull:?}");
    }
}

#[test]
fn rows_have_the_options_that_work() {
    let mut slots = bar(&[(1, "Strike", 1), (2, "Focus", 2)]);
    std::sync::Arc::make_mut(&mut slots[1].ability).is_passive = true;
    let vendor = busy_vendor(2);
    let options = |list: &str, key: &str| -> Vec<(String, RowOption)> {
        options_for(&TargetId::of(list, key), &vendor, &slots)
            .into_iter()
            .map(|(label, option)| (label.to_string(), option))
            .collect()
    };
    assert_eq!(
        options("abilities", "1"),
        [
            ("Use".to_string(), RowOption::Use(1)),
            ("Put on quickbar".to_string(), RowOption::PutOnQuickbar(1)),
        ]
    );
    assert!(options("abilities", "2").is_empty());
    let id = VENDOR_OFFER_ID_BASE | 2;
    let buy = ("Buy".to_string(), RowOption::Buy(id));
    assert_eq!(options("offers", &id.to_string()), [buy]);
    let back = RowOption::BuyBack("7.1".into());
    assert_eq!(options("buyback", "7.1"), [("Buy back".to_string(), back)]);
    assert!(options("buyback", "99").is_empty());
    assert_eq!(options("repair", "9001").len(), 2);
    assert!(options("page", "sale").is_empty());
}
