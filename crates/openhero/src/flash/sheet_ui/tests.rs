use super::*;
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
        let spec = shell_spec(id, Some([10.0, 20.0])).unwrap();
        spec.validate().unwrap();
        assert_eq!(spec.title.is_empty(), id == CHARACTER_ID);
        assert!(spec.close_on_escape && spec.draggable && !spec.modal);
        assert_eq!((spec.anchor.x, spec.anchor.y), (10.0, 20.0));
    }
    assert!(shell_spec("openhero_wardrobe", None).is_none());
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
                second: None,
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
                if !row.choices.is_empty() {
                    if row.choices.len() != 3 {
                        bad.borrow_mut()
                            .push(format!("{who} {} {:x?}", row.level, row.choices));
                    }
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

/// Draws the window `state` describes and gives every part's place in it.
fn drawn(state: &mut SheetState, companion_active: bool) -> Vec<(Rect, Option<Action>)> {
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
    let money = vec![CurrencyEntry::default(); 12];
    let mission_items = vec![item(50, None); 9];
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
        paint: Paint {
            scale: 1.0,
            left: if character { 0.0 } else { layout::SIDE_LEFT },
            top: if character { layout::STRIP } else { 0.0 },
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
            let action = world.get::<Action>(e).copied();
            (Rect::from_corners(min, min + size), action)
        })
        .collect()
}

#[test]
fn every_page_draws_inside_the_window() {
    let tree = |level, choices: &[u64], granted: &[u64]| super::super::discipline::TreeRow {
        level,
        choices: choices.to_vec(),
        granted: granted.to_vec(),
        picked: 1,
    };
    let styles = || {
        let sheet = super::super::discipline::StyleSheet {
            tree: (0..14)
                .rev()
                .map(|n| match n % 2 {
                    0 => tree(15 + n, &[1, 2, 3], &[4]),
                    _ => tree(15 + n, &[], &[5]),
                })
                .collect(),
            ..Default::default()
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
            second: None,
            second_unlocked: true,
            slots: [0; 8],
        };
        let abilities = (1..=5).map(|id| (id, ability(id))).collect();
        (key, Styles { sheet, abilities })
    };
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
                    for (rect, action) in &parts {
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
                                p.1,
                                Some(Action::Bag(_) | Action::Gear(_) | Action::OutfitSlot(_))
                            )
                        })
                        .map(|p| &p.0)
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
