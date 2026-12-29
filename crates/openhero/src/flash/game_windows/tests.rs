use super::*;
use crate::flash::vendor::{
    BuybackEntry, VENDOR_BUYBACK_ID_BASE, VENDOR_OFFER_ID_BASE, VendorOffer,
};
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
            for hud in [0.5, 1.0, 1.5] {
                let size = layout::frame_size(win, stage, hud);
                assert!(size.x <= stage.x && size.y <= stage.y, "{win:?} on {stage}");
            }
        }
    }
    assert!(frame_spec("openhero_wardrobe").is_none());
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
    let abilities = found(slots, &state.search);
    let rows = vendor_rows(
        vendor,
        &inventory,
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
        inventory: &inventory,
        credits: 500,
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
    children
        .into_iter()
        .map(|e| {
            let node = world.get::<Node>(e).unwrap();
            let min = Vec2::new(px(node.left), px(node.top));
            let size = Vec2::new(px(node.width), px(node.height));
            let act = world.get::<Part>(e).map(|p| p.1);
            (Rect::from_corners(min, min + size), act)
        })
        .collect()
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
    assert_eq!(menu.iter().filter(|p| works(p)).count(), MENU.len() - 1);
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
