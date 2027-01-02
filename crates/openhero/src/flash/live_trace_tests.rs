use super::*;
use flash_hud::Value;

pub(crate) static LIVE_STATE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn ensure_temp_settings_dir() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        let dir =
            std::env::temp_dir().join(format!("openhero-live-trace-tests-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        // SAFETY: Initialized once under `Once` while `LIVE_STATE_LOCK` serializes live tests.
        unsafe {
            std::env::set_var("OPENHERO_SETTINGS", &dir);
        }
    });
}

fn lock_live_state() -> std::sync::MutexGuard<'static, ()> {
    let guard = LIVE_STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    ensure_temp_settings_dir();
    guard
}

struct CreditsFileGuard {
    path: Option<std::path::PathBuf>,
    saved: Option<Vec<u8>>,
}

impl CreditsFileGuard {
    fn capture() -> Self {
        ensure_temp_settings_dir();
        let path = ::input::settings_dir()
            .map(|d| swtor_world::save::character_path(&d, swtor_world::save::DEFAULT_CHAR_ID));
        let saved = path.as_ref().and_then(|p| std::fs::read(p).ok());
        Self { path, saved }
    }

    fn current_credits(&self) -> i64 {
        self.saved
            .as_deref()
            .and_then(|b| std::str::from_utf8(b).ok())
            .and_then(|s| {
                swtor_world::save::SaveProfile::from_text(swtor_world::save::DEFAULT_CHAR_ID, s)
                    .ok()
            })
            .map_or(crate::taxi::START_CREDITS, |p| p.credits)
    }
}

impl Drop for CreditsFileGuard {
    fn drop(&mut self) {
        if let Some(ref path) = self.path {
            match &self.saved {
                Some(bytes) => {
                    let _ = std::fs::write(path, bytes);
                }
                None => {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
    }
}

#[test]
fn trace_live_ui_flows_end_to_end() {
    let Some(root) = tor_vfs::Install::find() else {
        eprintln!("skipping live trace: no SWTOR install found");
        return;
    };
    let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
    let game = flash_hud::game::GameData::new(install);

    // 1. Trace 5 real abilities from the live SWTOR .tor archives.
    let catalog_install = tor_vfs::Install::open(&root).expect("open SWTOR install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&catalog_install);
    let raw_abilities = catalog.records_starting_with(&catalog_install, "abl.jedi_knight.");
    let sample_abilities: Vec<_> = raw_abilities
        .iter()
        .filter_map(|(_id, name, fields)| {
            let ab = swtor_world::abilities::Ability::from_record(name, fields);
            let icon = ab
                .numbers
                .animation
                .as_deref()
                .filter(|s| !s.is_empty())?
                .to_string();
            Some((name.clone(), ab, icon))
        })
        .take(5)
        .collect();
    assert_eq!(
        sample_abilities.len(),
        5,
        "expected at least 5 real Jedi Knight abilities with icons in live .tor archives"
    );
    eprintln!("=== TRACE 1: 5 LIVE ABILITIES FROM .TOR ARCHIVES ===");
    for (i, (fqn, ab, icon)) in sample_abilities.iter().enumerate() {
        let ab_id = (i as u32) + 1;
        let icon_url = format!("img://gfx/icons/{icon}.dds:62,62");
        let img = game
            .image(&icon_url)
            .unwrap_or_else(|| panic!("ability {fqn} icon {icon_url} failed to decode from .tor"));
        assert!(
            img.rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0),
            "ability {fqn} icon {icon_url} had all-zero alpha"
        );
        let cd_s = ab.cooldown_ms().unwrap_or(0) as f64 / 1000.0;
        let range_m = ab.numbers.max_range_metres.unwrap_or(0.0) as f64;
        let range_ui = range_m / 10.0; // IconButtonIdAbility multiplies getsAbilityRangeMax by 10
        game.set_ability(
            ab_id,
            flash_hud::game::Ability {
                icon: icon.clone(),
                name: fqn.clone(),
                description: String::new(),
                level: 1,
                damage_type: "Energy".into(),
                gcd: 1.5,
                cooldown: cd_s,
                cooldown_charge: 0.0,
                range_min: 0.0,
                range_max: range_ui,
                energy_cost: 0.0,
                force_cost: ab.cost().map_or(0.0, |(_, c)| f64::from(c)),
                action_point_cost: 0.0,
                is_passive: false,
                cast_time: ab.numbers.casting_seconds.unwrap_or(0.0) as f64,
                channel_time: ab.numbers.channeling_seconds.unwrap_or(0.0) as f64,
                is_modal: false,
                is_auto_cast: false,
                on_equip: String::new(),
                has_effect_proc_visuals: false,
            },
        );
        let id_arg = [Value::Number(f64::from(ab_id))];
        let q_name = flash_hud::ext::dispatch_query(&game, "getsAbilityName", &id_arg);
        let q_icon = flash_hud::ext::dispatch_query(&game, "getsAbilityIcon", &id_arg);
        let q_range = flash_hud::ext::dispatch_query(&game, "getsAbilityRangeMax", &id_arg);
        let q_cd = flash_hud::ext::dispatch_query(&game, "getsAbilityCooldownDuration", &id_arg);
        assert_eq!(q_name, Some(Value::String(fqn.clone())));
        assert_eq!(q_icon, Some(Value::String(icon.clone())));
        eprintln!(
            "  [{ab_id}] {fqn} | icon={icon} ({}x{}) | authored_range={range_m:.1}m -> getsAbilityRangeMax={q_range:?} | cd={q_cd:?}s",
            img.width, img.height,
        );
    }

    // 2. Trace the real starter items from PrototypeCatalog + .tor icons.
    let mut inv = inventory_ui::PlayerInventory::default();
    inv.ensure_seeded("Jedi Consular", 1, Some(&catalog_install), Some(&catalog));
    eprintln!("=== TRACE 2: LIVE STARTER ITEMS FROM .TOR ARCHIVES ===");
    let worn: Vec<_> = inv.equipped.iter().flatten().cloned().collect();
    assert!(worn.len() >= 2, "starter items read from the install");
    for (slot, item) in worn.iter().enumerate() {
        assert!(inv.item_records.contains_key(&item.id));
        if item.icon.is_empty() {
            continue;
        }
        let icon_url = format!("img://gfx/icons/{}.dds:62,62", item.icon);
        let img = game
            .image(&icon_url)
            .unwrap_or_else(|| panic!("item {} icon {} failed to decode", item.name, icon_url));
        assert!(img.rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
        let dragger = inventory_ui::PlayerInventory::dragger_args_for_item(item);
        assert_eq!(dragger.len(), 9);
        eprintln!(
            "  bag[{slot}] id={} {} | icon={} ({}x{}) | slot={:?} | dragger_args={}",
            item.id,
            item.name,
            item.icon,
            img.width,
            img.height,
            item.equip_slot,
            dragger.len(),
        );
    }

    // 3. Trace SWTORVirtualRoom floating-point img:// URL & camera math.
    let vr_url = "img://rtt_csheet_pc:473.95,558.05";
    let parsed = flash_hud::game::resolve_image_address(vr_url).expect("parse float rtt url");
    assert_eq!(parsed.target_size, (474, 558));
    game.set_dynamic_image(
        "img://rtt_csheet_pc",
        flash_hud::game::Image {
            width: 474,
            height: 558,
            rgba: vec![255; 474 * 558 * 4],
        },
    );
    let vr_img = game.image(vr_url).expect("fetch rtt_csheet_pc");
    assert_eq!((vr_img.width, vr_img.height), (474, 558));
    let mut vr = crate::portrait::VirtualRoomState::default();
    let start_zoom = vr.zoom;
    vr.activate("rtt_csheet_pc", Some((474.0, 558.0)), 1.0);
    vr.rotate(0.3);
    vr.scroll_zoom(1.0);
    assert!(vr.active);
    assert!((vr.yaw - 0.3).abs() < 1e-5);
    // One wheel notch in brings the camera a quarter metre closer.
    assert!((vr.zoom - (start_zoom - 0.25)).abs() < 1e-5);
    eprintln!(
        "=== TRACE 3: VIRTUAL ROOM === url={} -> {}x{}, yaw={:.2}rad, zoom={:.2}m",
        vr_url, vr_img.width, vr_img.height, vr.yaw, vr.zoom
    );

    // 4. Trace live loc:* string tables and Character Sheet Story Era deeplink.
    let loc_details = game
        .translate("loc:2289:charactersheet")
        .expect("translate loc:2289:charactersheet");
    let loc_title = game
        .translate("loc:2290:CharacterSheet")
        .expect("translate mixed-case loc:2290:CharacterSheet");
    let loc_upper = game
        .translate("loc:2289:charactersheet:u")
        .expect("translate uppercase");
    let loc_lower = game
        .translate("loc:2289:charactersheet:l")
        .expect("translate lowercase");
    assert!(!loc_details.contains("loc:"));
    assert!(!loc_title.contains("loc:"));
    assert_eq!(loc_upper, loc_details.to_uppercase());
    assert_eq!(loc_lower, loc_details.to_lowercase());
    let era = flash_hud::ext::dispatch_query(&game, "getsActiveEraDetails", &[]);
    let Some(Value::List(era_items)) = era else {
        panic!("expected 12-element getsActiveEraDetails list");
    };
    assert_eq!(era_items.len(), 12);
    eprintln!(
        "=== TRACE 4: LIVE LOC & ERA === 2289={loc_details:?} 2290={loc_title:?} era_len={}",
        era_items.len()
    );

    // 5. Trace live GUIProfiles discovery and XML parsing.
    let profiles = game.default_profiles();
    assert!(
        !profiles.is_empty(),
        "expected default GUI profiles in .tor"
    );
    let default_opts = game.profile("default");
    assert!(
        !default_opts.is_empty(),
        "expected parsed options in default GUI profile"
    );
    eprintln!(
        "=== TRACE 5: GUI PROFILES === {} default profiles, default.xml has {} options",
        profiles.len(),
        default_opts.len()
    );

    // 6. Trace live swtor_fonts.gfx DefineFont3 -> TTF extraction.
    let font_install = tor_vfs::Install::open(&root).expect("open SWTOR install");
    let (ttf_bytes, _swf) =
        flash_hud::load_game_ttf_and_swf(&font_install, "SWTOREuro", false, false)
            .expect("extract SWTOREuro TTF from live swtor_fonts.gfx");
    assert!(
        ttf_bytes.len() > 10_000,
        "expected valid SWTOREuro TTF bytes"
    );
    eprintln!(
        "=== TRACE 6: LIVE FONT === SWTOREuro extracted {} bytes",
        ttf_bytes.len()
    );
}

#[test]
fn trace_live_vendor_stock_buy_sell_buyback_and_armor_stats() {
    let Some(root) = tor_vfs::Install::find() else {
        eprintln!("skipping live vendor/armor trace: no SWTOR install found");
        return;
    };
    let _state_guard = lock_live_state();
    let _credits_guard = CreditsFileGuard::capture();
    let game_install = tor_vfs::Install::open(&root).expect("open SWTOR install");
    let game = flash_hud::game::GameData::new(game_install);
    let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);

    // 1. Open 3 real Tython vendor NPCs, decode Npc::from_fields, resolve stock,
    //    decode every item icon from .tor, and verify getsItemCost.
    let vendor_fqns = [
        "npc.location.tython.vendor.the_gnarls.vendor_medium_armor",
        "npc.location.tython.vendor.the_gnarls.vendor_weapons",
        "npc.location.tython.vendor.the_gnarls.vendor_general_goods",
    ];
    let mut medium_armor_offers = Vec::new();
    let mut medium_armor_npc = None;

    eprintln!("=== TRACE R1.1: LIVE TYTHON VENDORS FROM .TOR ARCHIVES ===");
    for fqn in vendor_fqns {
        let fields = catalog
            .fields_by_name(&install, fqn)
            .unwrap_or_else(|e| panic!("missing vendor NPC {fqn}: {e}"));
        let npc = fmt_swtor::gom::known::Npc::from_fields(&fields);
        assert!(
            !npc.vendor_packages.is_empty(),
            "expected non-empty npcVendorPackages for {fqn}"
        );

        let offers =
            vendor::resolve_stock_for_packages(&install, &catalog, &npc.vendor_packages, 1);
        assert!(
            !offers.is_empty(),
            "expected resolved vendor stock for {fqn} (packages={:?})",
            npc.vendor_packages
        );

        for offer in &offers {
            let icon_url = format!("img://gfx/icons/{}.dds:62,62", offer.item.icon);
            let img = game.image(&icon_url).unwrap_or_else(|| {
                panic!(
                    "vendor {fqn} item {} icon {icon_url} failed to decode from .tor",
                    offer.fqn
                )
            });
            assert!(
                img.rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0),
                "vendor {fqn} item {} icon had all-zero alpha",
                offer.fqn
            );

            game.set_item(offer.item.clone());
            game.set_item_sell_value(offer.ui_id, offer.sell_value);
            game.set_item_armor_type(offer.ui_id, offer.armor_type.clone());

            let cost = flash_hud::ext::dispatch_query(
                &game,
                "getsItemCost",
                &[Value::Number(f64::from(offer.ui_id))],
            );
            assert_eq!(
                cost,
                Some(Value::List(vec![
                    Value::Number(f64::from(offer.sell_value)),
                    Value::String("Credits".into()),
                    Value::String("credits".into()),
                ])),
                "getsItemCost mismatch for vendor offer {}",
                offer.fqn
            );
            assert_eq!(
                flash_hud::ext::dispatch_query(
                    &game,
                    "getsItemIsBuyBack",
                    &[Value::Number(f64::from(offer.ui_id))],
                ),
                Some(Value::Bool(false))
            );
        }

        eprintln!(
            "  {fqn} | packages={:?} | repair={} | offers={} | sample={}",
            npc.vendor_packages,
            npc.vendor_repair,
            offers.len(),
            offers[0].item.name
        );

        if fqn.ends_with("vendor_medium_armor") {
            medium_armor_offers = offers;
            medium_armor_npc = Some(npc);
        }
    }

    // 2. Trace real .tor armor items across Light, Medium, Heavy, and Adaptive.
    eprintln!("=== TRACE R1.2: LIVE .TOR ARMOR RATINGS ACROSS WEIGHTS ===");
    inventory_ui::set_player_armor_weight(fmt_swtor::gom::known::ARMOR_LIGHT);
    let adaptive_fqn = vec!["itm.custom.vanity.origin_story.tython.knight.armor_chest".to_string()];
    let adaptive_light =
        inventory_ui::items_with_meta_from_records(&install, &catalog, &adaptive_fqn)
            .pop()
            .flatten()
            .expect("adaptive chest at light proficiency");

    inventory_ui::set_player_armor_weight(fmt_swtor::gom::known::ARMOR_HEAVY_STANDARD);
    let armor_specs = [
        ("itm.eq.random.chest.light.premium.level_002", "Light Armor"),
        (
            "itm.eq.random.chest.medium.premium.level_002",
            "Medium Armor",
        ),
        ("itm.eq.random.chest.heavy.premium.level_002", "Heavy Armor"),
        (
            "itm.custom.vanity.origin_story.tython.knight.armor_chest",
            "Adaptive Armor",
        ),
    ];
    let armor_fqns: Vec<String> = armor_specs.iter().map(|(f, _)| (*f).to_string()).collect();
    let resolved_armors =
        inventory_ui::items_with_meta_from_records(&install, &catalog, &armor_fqns);
    assert_eq!(resolved_armors.len(), 4);
    let mut ratings = Vec::new();
    for (idx, (fqn, expected_type)) in armor_specs.iter().enumerate() {
        let res = resolved_armors[idx]
            .as_ref()
            .unwrap_or_else(|| panic!("expected armor record {fqn} to resolve from .tor"));
        assert!(
            res.entry.armor_rating > 0,
            "expected non-zero armor_rating from cbtArmorPerLevel for {fqn}"
        );
        assert_eq!(
            res.armor_type, *expected_type,
            "armor_type mismatch for {fqn}"
        );

        let ui_id = 40_000 + idx as u32;
        let mut ui_entry = res.entry.clone();
        ui_entry.id = ui_id;
        game.set_item(ui_entry);
        game.set_item_armor_type(ui_id, res.armor_type.clone());
        assert_eq!(
            flash_hud::ext::dispatch_query(
                &game,
                "getsItemArmorType",
                &[Value::Number(f64::from(ui_id))]
            ),
            Some(Value::String((*expected_type).to_string()))
        );
        ratings.push(res.entry.armor_rating);
        eprintln!(
            "  {fqn} | name={:?} | type={} | armor_rating={} | sell={}",
            res.entry.name, res.armor_type, res.entry.armor_rating, res.sell_value
        );
    }
    assert!(
        ratings[0] < ratings[1] && ratings[1] < ratings[2],
        "expected Light < Medium < Heavy armor_rating: {ratings:?}"
    );
    assert!(
        ratings[3] > adaptive_light.entry.armor_rating,
        "expected adaptive chest rating under Heavy ({}) > Light ({})",
        ratings[3],
        adaptive_light.entry.armor_rating
    );
    inventory_ui::set_player_armor_weight(0);

    // 3. Buy an armor piece from medium armor vendor, equip it, sync combat armor,
    //    verify Character Sheet & sim::resolve mitigation, then trace sell & buyback.
    let armor_offer = medium_armor_offers
        .iter()
        .find(|o| o.item.equip_slot.is_some() && o.item.armor_rating > 0)
        .expect("medium armor vendor should offer at least one armor piece with armor_rating > 0")
        .clone();

    let _npc_meta = medium_armor_npc.expect("medium armor npc");
    let mut session = vendor::VendorSession::default();
    session.open = true;
    session.vendor_record = vendor_fqns[0].into();
    session.vendor_name = "Medium Armor Vendor".into();
    session.vendor_pos = [0, 0, 0];
    session.can_repair = true;
    session.offers = medium_armor_offers.clone();
    let mut inv = inventory_ui::PlayerInventory::default();
    let mut taxis = crate::taxi::Taxis::default();
    taxis.set_credits(25_000);
    let mut purse = super::currencies::Purse::default();

    assert!(session.buy_offer(
        armor_offer.ui_id,
        armor_offer.unique_id,
        -1,
        &mut inv,
        &mut taxis,
        &mut purse,
        None,
        Some(&install),
    ));
    assert_eq!(taxis.credits(), 25_000 - i64::from(armor_offer.buy_price));
    assert_eq!(inv.bag_used(), 1);
    let bought_item = inv.bag[0]
        .as_ref()
        .expect("bought armor in bag slot 1")
        .clone();
    assert_eq!(bought_item.armor_rating, armor_offer.item.armor_rating);

    // Equip bought armor and verify sim::Unit.stats.armour, char_stats, and sim::resolve mitigation.
    let mut sim_game = crate::config::new_game(false);
    crate::armory::sync_player_armor(&mut sim_game, inv.total_armor_rating(), 2);
    let me_unarmored = sim_game.world.unit(viewer::PLAYER).expect("player unit");
    assert_eq!(me_unarmored.stats.armour, 0);
    let unarmored_inputs = char_stats::Inputs::from_unit(me_unarmored, 2);
    let unarmored_surv = char_stats::numbers(&unarmored_inputs).survivability;
    let strike = sim::resolve::Strike {
        attack: sim::resolve::Attack::Melee,
        damage_type: sim::resolve::DamageType::Kinetic,
        damage: 100_000,
        can_crit: false,
        periodic: false,
    };
    let attacker = sim::resolve::Stats {
        accuracy: 1200,
        ..sim::resolve::Stats::STANDARD_ENEMY
    };
    let sim::resolve::Outcome::Hit {
        amount: unarmored_dmg,
        ..
    } = sim::resolve::resolve(
        strike,
        &attacker,
        &me_unarmored.stats,
        &mut sim::resolve::Rng(7),
    )
    else {
        panic!("expected unarmored hit");
    };

    assert!(matches!(
        inv.use_item_by_id(bought_item.id),
        inventory_ui::UseItemOutcome::Equipped { .. }
    ));
    let total_armor = inv.total_armor_rating();
    assert_eq!(total_armor, armor_offer.item.armor_rating);
    assert!(total_armor > 0);
    crate::armory::sync_player_armor(&mut sim_game, total_armor, 2);
    let me_armored = sim_game.world.unit(viewer::PLAYER).expect("player unit");
    assert!(me_armored.stats.armour > 0);

    let mut armored_inputs = char_stats::Inputs::from_unit(me_armored, 2);
    armored_inputs.armour_rating = f64::from(total_armor);
    let armored_surv = char_stats::numbers(&armored_inputs).survivability;
    assert!(armored_surv > unarmored_surv);
    let details = char_stats::detail_fields(&armored_inputs);
    let sheet_armor = details
        .iter()
        .find(|(k, _)| k == "armorRating")
        .and_then(|(_, v)| match v {
            Value::Number(n) => Some(*n),
            _ => None,
        })
        .unwrap_or(0.0);
    let sheet_dr = details
        .iter()
        .find(|(k, _)| k == "defenseDamageReduction")
        .and_then(|(_, v)| match v {
            Value::Number(n) => Some(*n),
            _ => None,
        })
        .unwrap_or(0.0);
    assert!(
        sheet_armor > 0.0,
        "expected positive armorRating on character sheet"
    );
    assert!(
        sheet_dr > 0.0,
        "expected positive defenseDamageReduction on character sheet"
    );

    let sim::resolve::Outcome::Hit {
        amount: armored_dmg,
        ..
    } = sim::resolve::resolve(
        strike,
        &attacker,
        &me_armored.stats,
        &mut sim::resolve::Rng(7),
    )
    else {
        panic!("expected armored hit");
    };
    assert!(
        armored_dmg < unarmored_dmg,
        "expected equipped armor ({total_armor}) to reduce Kinetic damage ({armored_dmg} < {unarmored_dmg})"
    );
    eprintln!(
        "=== TRACE R1.3: ARMOR EQUIP -> STATS === item={} rating={} sheet_dr={:.2}% dmg: {} -> {}",
        armor_offer.item.name, total_armor, sheet_dr, unarmored_dmg, armored_dmg
    );

    // Unequip and confirm stats return to 0.
    assert!(matches!(
        inv.use_item_by_id(bought_item.id),
        inventory_ui::UseItemOutcome::Unequipped { .. }
    ));
    crate::armory::sync_player_armor(&mut sim_game, inv.total_armor_rating(), 2);
    assert_eq!(inv.total_armor_rating(), 0);
    assert_eq!(sim_game.world.unit(viewer::PLAYER).unwrap().stats.armour, 0);

    // 4. Sell + buyback round-trip:
    //    (a) Same-session refund returns full purchase price without entering buyback.
    let credits_before_refund = taxis.credits();
    assert!(session.sell_bag_item(bought_item.id, &mut inv, &mut taxis, &mut purse, None));
    assert_eq!(
        taxis.credits(),
        credits_before_refund + i64::from(armor_offer.buy_price)
    );
    assert_eq!(inv.bag_used(), 0);
    assert!(session.buyback.is_empty());

    //    (b) Pre-owned real .tor item sold -> enters buyback -> getsItemIsBuyBack=true -> bought back.
    let owned_slot = inv
        .add_item_to_bag(
            &install,
            &catalog,
            "itm.eq.random.chest.medium.premium.level_002",
        )
        .expect("add real chestpiece to bag");
    let owned_item = inv.bag[(owned_slot as usize) - 1]
        .as_ref()
        .expect("owned chestpiece")
        .clone();
    let expected_sell = inv.sell_value_of(&owned_item);
    assert!(expected_sell > 0);
    let credits_before_sell = taxis.credits();
    assert!(session.sell_bag_item(owned_item.id, &mut inv, &mut taxis, &mut purse, None));
    assert_eq!(
        taxis.credits(),
        credits_before_sell + i64::from(expected_sell)
    );
    assert_eq!(inv.bag_used(), 0);
    assert_eq!(session.buyback.len(), 1);

    let bb_id = vendor::VENDOR_BUYBACK_ID_BASE;
    let mut bb_ui_entry = session.buyback[0].item.clone();
    bb_ui_entry.id = bb_id;
    game.set_item(bb_ui_entry);
    game.set_buyback_items(std::collections::HashSet::from([bb_id]));
    assert_eq!(
        flash_hud::ext::dispatch_query(
            &game,
            "getsItemIsBuyBack",
            &[Value::Number(f64::from(bb_id))]
        ),
        Some(Value::Bool(true))
    );

    assert!(session.buyback_item(bb_id, -1, &mut inv, &mut taxis, None, Some(&install)));
    assert_eq!(taxis.credits(), credits_before_sell);
    assert!(session.buyback.is_empty());
    assert_eq!(inv.bag_used(), 1);
    assert_eq!(inv.bag[0].as_ref().unwrap().name, owned_item.name);

    //    (c) Sell Junk sells only quality <= 1 items and preserves gear.
    let junk_slot = inv
        .put_in_bag(
            flash_hud::panels::ItemEntry {
                name: "Scrap Metal".into(),
                quality: crate::loot_tables::QUALITY_CHEAP,
                stack_count: 2,
                ..Default::default()
            },
            Some("itm.loot.global.junk.test"),
        )
        .expect("insert junk");
    let junk_id = inv.bag[(junk_slot as usize) - 1].as_ref().unwrap().id;
    inv.set_item_meta(junk_id, 15, String::new());
    let credits_before_junk = taxis.credits();
    let sold_junk = session.sell_junk(&mut inv, &mut taxis, &mut purse, None);
    assert_eq!(sold_junk, 1);
    assert_eq!(taxis.credits(), credits_before_junk + 30);
    assert_eq!(inv.bag_used(), 1);
    assert_eq!(inv.bag[0].as_ref().unwrap().name, owned_item.name);
}

#[test]
fn trace_live_mission_rewards_end_to_end() {
    let Some(root) = tor_vfs::Install::find() else {
        eprintln!("skipping live mission reward trace: no SWTOR install found");
        return;
    };
    let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
    let missions = swtor_world::quests::Missions::load(&install, &catalog, "en-us");

    // 1. Verify at least 3 real quests in qstRewardsInfoPrototype (including Dark Temptations
    //    and Tython quests) carry real provided and selectable rewards.
    let target_mission = missions
        .iter()
        .find(|m| m.name == "qst.location.tython.class.jedi_knight.5_dark_temptations")
        .expect("expected Dark Temptations in live .tor");
    let target_quest_id = target_mission.id;
    let target_items = missions.rewards.items(target_quest_id);
    assert!(
        !target_items.is_empty(),
        "expected reward items for quest {target_quest_id:x}"
    );
    assert!(
        target_items.iter().any(|it| it.is_provided)
            && target_items.iter().any(|it| !it.is_provided),
        "expected both provided (is_provided=true) and selectable (is_provided=false) items on {target_quest_id:x}"
    );

    let mut tython_with_rewards: Vec<&swtor_world::quests::Mission> = missions
        .iter()
        .filter(|m| {
            !m.hidden && m.name.contains("tython") && !missions.rewards.items(m.id).is_empty()
        })
        .collect();
    tython_with_rewards.sort_by_key(|m| m.id);
    assert!(
        tython_with_rewards.len() >= 2,
        "expected at least 2 Tython quests with item rewards in qstRewardsInfoPrototype"
    );

    let mut sampled_quests: Vec<&swtor_world::quests::Mission> = vec![target_mission];
    for m in tython_with_rewards {
        if m.id != target_quest_id {
            sampled_quests.push(m);
            if sampled_quests.len() >= 3 {
                break;
            }
        }
    }
    assert!(sampled_quests.len() >= 3);

    eprintln!("=== TRACE R2: LIVE MISSION REWARDS FROM .TOR ARCHIVES ===");
    for m in &sampled_quests {
        let items = missions.rewards.items(m.id);
        let provided_cnt = items.iter().filter(|it| it.is_provided).count();
        let selectable_cnt = items.iter().filter(|it| !it.is_provided).count();
        eprintln!(
            "  {:016x} {} | level={:?} | total_items={} (provided={}, selectable={})",
            m.id,
            m.label(),
            m.level,
            items.len(),
            provided_cnt,
            selectable_cnt
        );
    }

    let player = mission_reward::RewardPlayer {
        class: "jedi_knight".into(),
        advanced: "guardian",
        discipline: "defense",
        level: 50,
        ..Default::default()
    };
    let ctx = player.context(&install, &catalog);
    assert!(ctx.class_id.is_some() && ctx.discipline_id.is_some());
    // Find a quest among sampled or all missions that resolves both provided and selectable
    // items for jedi_knight so we exercise the full choice + provided materialization flow.
    let probe_mission = std::iter::once(target_mission)
        .chain(
            missions
                .iter()
                .filter(|m| !m.hidden && m.name.contains("tython")),
        )
        .find(|m| {
            let items = missions.rewards.items(m.id);
            let level = m.level.unwrap_or(1).max(1);
            let class_id = catalog.id_by_name(&install, "class.pc.jedi_knight");
            let has_prov = items.iter().any(|it| {
                it.is_provided
                    && it.is_for(class_id, level, |c| {
                        swtor_world::conditions::evaluate_by_id(&install, &catalog, c, &ctx)
                            == Some(true)
                    })
            });
            let has_sel = items.iter().any(|it| {
                !it.is_provided
                    && it.is_for(class_id, level, |c| {
                        swtor_world::conditions::evaluate_by_id(&install, &catalog, c, &ctx)
                            == Some(true)
                    })
            });
            has_prov && has_sel
        })
        .unwrap_or(target_mission);

    // Every discipline has its record, and a mission whose rewards are gear
    // gives each role its own.
    for list in ::input::options::DISCIPLINES {
        for d in list {
            let name = swtor_world::conditions::discipline_record(d.advanced, d.key);
            assert!(
                catalog.id_by_name(&install, &name).is_some(),
                "no record {name}"
            );
        }
    }
    let gear = |discipline: &'static str| -> std::collections::BTreeSet<(u64, u64)> {
        let who = mission_reward::RewardPlayer {
            discipline,
            ..player.clone()
        };
        let ctx = who.context(&install, &catalog);
        let mut met = std::collections::HashMap::new();
        missions
            .iter()
            .flat_map(|m| {
                let level = m.level.unwrap_or(1).max(1);
                missions
                    .rewards
                    .items(m.id)
                    .iter()
                    .map(move |i| (m.id, level, i))
            })
            .filter(|(_, level, i)| {
                !i.conditions.is_empty()
                    && i.is_for(ctx.class_id, *level, |c| {
                        *met.entry(c).or_insert_with(|| {
                            swtor_world::conditions::evaluate_by_id(&install, &catalog, c, &ctx)
                                == Some(true)
                        })
                    })
            })
            .map(|(m, _, i)| (m, i.item))
            .collect()
    };
    let (tank, damage) = (gear("defense"), gear("vigilance"));
    eprintln!("gear rewards: tank {}, damage {}", tank.len(), damage.len());
    assert!(!tank.is_empty() && !damage.is_empty() && tank != damage);

    let _state_guard = lock_live_state();
    let credits_guard = CreditsFileGuard::capture();

    struct FlashHudActiveGuard(bool);
    impl Drop for FlashHudActiveGuard {
        fn drop(&mut self) {
            crate::story::set_flash_hud_active(self.0);
        }
    }
    let _guard = FlashHudActiveGuard(crate::story::flash_hud_active());
    let _ = crate::story::take_queued_mission_rewards();
    crate::story::set_flash_hud_active(true);

    let mut game = crate::config::new_game(false);
    game.player_level = u8::try_from(probe_mission.level.unwrap_or(1).clamp(1, 80)).unwrap_or(1);
    crate::story::complete_mission_reward(&mut game, probe_mission, &missions, (50, 0));
    let queued = crate::story::take_queued_mission_rewards();
    assert_eq!(queued.len(), 1, "expected 1 queued mission reward");
    let q = queued.into_iter().next().unwrap();
    assert_eq!(q.quest_id, probe_mission.id);

    let resolved =
        mission_reward::resolve_queued_reward(q, &missions.rewards, &player, &install, &catalog)
            .expect("resolve live queued mission reward");
    assert!(
        !resolved.provided_items.is_empty(),
        "expected resolved provided_items for {}",
        probe_mission.label()
    );
    assert!(
        !resolved.selectable_items.is_empty(),
        "expected resolved selectable_items for {}",
        probe_mission.label()
    );

    // Verify setMissionRewardData (13), setMissionRewardItems (10*N), setMissionRewardSelectedItems (10*M),
    // and flash_hud::panels::MissionRewards::push_values (!is_provided flag).
    let data_args = mission_reward::build_reward_data_args(&resolved);
    assert_eq!(data_args.len(), 13);
    assert_eq!(data_args[0], Value::Number(f64::from(resolved.ui_id)));
    assert_eq!(data_args[1], Value::String(resolved.title.clone()));

    let prov_args = mission_reward::build_reward_items_args(&resolved.provided_items);
    assert_eq!(prov_args.len(), resolved.provided_items.len() * 10);
    for chunk in prov_args.chunks_exact(10) {
        assert_eq!(chunk[0], Value::Number(flash_hud::panels::ICON_TYPE_ITEM));
        assert_eq!(chunk[9], Value::Bool(true));
    }

    let sel_args = mission_reward::build_reward_items_args(&resolved.selectable_items);
    assert_eq!(sel_args.len(), resolved.selectable_items.len() * 10);
    for chunk in sel_args.chunks_exact(10) {
        assert_eq!(chunk[0], Value::Number(flash_hud::panels::ICON_TYPE_ITEM));
        assert_eq!(chunk[9], Value::Bool(true));
    }

    let mut journal_vals = Vec::new();
    let panel_rewards = flash_hud::panels::MissionRewards {
        experience: resolved.experience,
        credits: resolved.credits.max(0) as u32,
        items: resolved
            .provided_items
            .iter()
            .chain(resolved.selectable_items.iter())
            .map(|it| flash_hud::panels::RewardItemEntry {
                id: it.ui_id,
                name: it.name.clone(),
                icon: it.icon.clone(),
                quality: it.quality,
                count: it.count,
                is_provided: it.is_provided,
            })
            .collect(),
    };
    panel_rewards.push_values(&mut journal_vals);
    assert_eq!(
        journal_vals.len(),
        3 + (resolved.provided_items.len() + resolved.selectable_items.len()) * 10
    );
    assert_eq!(
        journal_vals[12],
        Value::Bool(false),
        "provided item selectable=false"
    );
    let first_sel_idx = 3 + resolved.provided_items.len() * 10 + 9;
    assert_eq!(
        journal_vals[first_sel_idx],
        Value::Bool(true),
        "selectable item selectable=true"
    );

    let tmp = std::env::temp_dir().join("openhero_live_trace_pending_rewards.json");
    let _ = std::fs::remove_file(&tmp);
    let mut pending = mission_reward::PendingRewards {
        persistence_override: Some(tmp.clone()),
        ..Default::default()
    };
    pending.enqueue(resolved.clone(), Some(999));
    assert!(tmp.exists());

    // Reload from disk to verify full 64-bit item ID persistence.
    let mut reloaded = mission_reward::PendingRewards {
        persistence_override: Some(tmp.clone()),
        ..Default::default()
    };
    reloaded.load_for_toon(Some(999));
    assert_eq!(reloaded.queue.len(), 1);
    assert_eq!(
        reloaded.queue[0].provided_items[0].item_id,
        resolved.provided_items[0].item_id
    );

    let mut inv = inventory_ui::PlayerInventory::default();
    let mut purse = super::currencies::Purse::default();
    // Invalid selectable item ID must be rejected without modifying queue, bag, or XP.
    assert!(!reloaded.accept_front(
        resolved.ui_id,
        0xDEAD_BEEF,
        &mut game,
        &mut inv,
        &mut purse,
        Some(&missions),
        Some(&install),
        Some(&catalog),
        None,
    ));
    assert_eq!(reloaded.queue.len(), 1);
    assert_eq!(inv.bag_used(), 0);

    // Valid accept awards chosen selectable item + all provided items + XP + credits.
    let chosen = resolved.selectable_items[0].clone();
    let expected_slots: usize = resolved
        .provided_items
        .iter()
        .chain(std::iter::once(&chosen))
        .map(mission_reward::ResolvedRewardItem::slots_needed)
        .sum();
    let xp_before = game.player_xp;
    let level_before = game.player_level;

    assert!(reloaded.accept_front(
        resolved.ui_id,
        chosen.ui_id,
        &mut game,
        &mut inv,
        &mut purse,
        Some(&missions),
        Some(&install),
        Some(&catalog),
        None,
    ));
    assert!(reloaded.queue.is_empty());
    assert!(!tmp.exists());
    assert_eq!(inv.bag_used(), expected_slots);

    let bag_names: Vec<String> = inv.bag.iter().flatten().map(|it| it.name.clone()).collect();
    for p in &resolved.provided_items {
        assert!(
            bag_names.contains(&p.name),
            "expected provided item {:?} in bag: {:?}",
            p.name,
            bag_names
        );
    }
    assert!(
        bag_names.contains(&chosen.name),
        "expected chosen item {:?} in bag: {:?}",
        chosen.name,
        bag_names
    );
    if resolved.experience > 0 {
        assert!(
            game.player_xp > xp_before || game.player_level > level_before,
            "expected XP grant after accept_front"
        );
    }

    // Drain any queued credits via taxi::track on a minimal headless World/App
    // (preserving any pre-existing taxis.credits file).
    if resolved.credits > 0 {
        let credits_before = credits_guard.current_credits();
        let mut app = bevy::prelude::App::new();
        app.insert_resource(Time::<()>::default());
        app.insert_resource(crate::taxi::Taxis::default());
        app.insert_resource(game);
        app.add_systems(Update, crate::taxi::track);
        app.update();
        let taxis = app.world().resource::<crate::taxi::Taxis>();
        assert!(
            taxis.credits() >= credits_before + resolved.credits,
            "expected Taxis credits ({}) to include mission reward ({}) over baseline ({})",
            taxis.credits(),
            resolved.credits,
            credits_before
        );
    }

    // Verify clear() removes persisted rewards file (openhero_reset_quests flow).
    let tmp_clear = std::env::temp_dir().join("openhero_live_trace_clear_rewards.json");
    let _ = std::fs::remove_file(&tmp_clear);
    let mut to_clear = mission_reward::PendingRewards {
        persistence_override: Some(tmp_clear.clone()),
        loaded_toon: Some(Some(999)),
        ..Default::default()
    };
    to_clear.enqueue(resolved, Some(999));
    assert!(tmp_clear.exists());
    to_clear.clear(None);
    assert!(to_clear.queue.is_empty());
    assert!(!tmp_clear.exists());
}

#[test]
fn trace_live_elevator_floor_names_end_to_end() {
    let Some(root) = tor_vfs::Install::find() else {
        eprintln!("skipping live elevator trace: no SWTOR install found");
        return;
    };
    let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
    let source = swtor_world::catalog::InstallSource {
        catalog: &catalog,
        install: &install,
    };

    // 1. Verify ElevatorStrings::load and wnkPackagesPrototype concrete IDs from live .tor.
    let strings = swtor_world::elevators::ElevatorStrings::load(&install);
    let packages = swtor_world::elevators::read_packages(&source);
    assert!(
        !packages.is_empty(),
        "expected non-empty wnkPackagesPrototype in live .tor"
    );

    let expected_floors = [
        (1, "Level 1"),
        (11, "Trooper Airlock"),
        (83, "Okara Droid Factory"),
        (5452, "Karagga's Palace"),
        (5652, "Ground Level"),
    ];
    for (id, want) in expected_floors {
        assert_eq!(
            strings.floor_name(id),
            Some(want),
            "unexpected floor name for id {id}"
        );
    }

    let expected_titles = [
        (1, "Elevator"),
        (2, "Shuttle Door"),
        (11, "Shuttle Controls"),
        (10035, "Turbolift"),
    ];
    for (id, want) in expected_titles {
        assert_eq!(
            strings.title(id),
            Some(want),
            "unexpected title for id {id}"
        );
    }

    // 2. Load a real area containing elevator panels and run openhero::elevators::read + open.
    //    Check Coruscant (4611686019047870293), Dromund Kaas (4611686019618382666), and Tython.
    let candidate_areas = [
        "4611686019047870293",
        "4611686019618382666",
        "4611686019869492753",
    ];
    let mut verified_area = None;
    for area_id in candidate_areas {
        let Ok(parsed) = swtor_world::areas::ParsedArea::read(&install, area_id) else {
            continue;
        };
        let (area, spawners, _) = swtor_world::spawners::area_spawners_from(&parsed);
        let placeable_spawners: Vec<_> = spawners
            .into_iter()
            .filter(|s| s.kind == swtor_world::spawners::SpawnerKind::Placeable)
            .collect();
        let infos = swtor_world::placeables::placeable_infos(&source, &placeable_spawners);
        let (panels, markers) =
            crate::elevators::read(&install, &catalog, area_id, Some(&parsed), &infos);
        crate::elevators::set_markers(markers);
        if panels.is_empty() {
            continue;
        }

        // Find a panel whose package has .stb floor names and at least one distinct floor
        // reachable when opened.
        let mut stb_panel_info = None;
        for (idx, panel) in &panels {
            let info = &infos[*idx];
            let Some(pkg_id) = info.elevator_package else {
                continue;
            };
            let Some(pkg) = packages.get(&pkg_id) else {
                continue;
            };
            let stb_floors: Vec<String> = pkg
                .floors
                .iter()
                .filter_map(|f| f.name_string.and_then(|id| strings.floor_name(id)))
                .map(str::to_string)
                .collect();
            let stb_title = pkg.title_string.and_then(|id| strings.title(id));
            if !stb_floors.is_empty()
                && let Some(title) = stb_title
            {
                stb_panel_info = Some((panel.record.clone(), title.to_string(), stb_floors));
                break;
            }
        }
        let Some((target_record, want_title, want_floors)) = stb_panel_info else {
            continue;
        };

        let mut interactables: Vec<play::interact::Interactable> = infos
            .iter()
            .enumerate()
            .map(|(i, info)| play::interact::Interactable {
                id: (i + 1) as u64,
                kind: play::interact::InteractableKind::Terminal,
                name: info.record.clone(),
                record: info.record.clone(),
                position: info.position,
                bounds: None,
                reach_m: play::interact::DEFAULT_INTERACT_REACH_M,
                channel_ms: 0,
                closed: false,
                destroys: info.destroys,
                use_ability: None,
                restricted: false,
                phased_out: false,
                collider_index: None,
            })
            .collect();
        let use_ms: Vec<Option<u64>> = infos.iter().map(|i| i.use_ms).collect();
        crate::elevators::install_panels(&mut interactables, 1, panels, &use_ms);

        let item = interactables
            .iter()
            .find(|it| it.name == want_title)
            .unwrap_or_else(|| {
                panic!(
                    "expected interactable with .stb title {want_title:?} for {target_record} in area {area_id}"
                )
            });
        assert_eq!(item.name, want_title);

        let mut game = crate::config::new_game(false);
        game.log.clear();
        assert!(crate::elevators::ask(item.id));

        let mut app = bevy::prelude::App::new();
        app.insert_resource(game);
        app.insert_resource(crate::QuestIndex::default());
        app.insert_resource(viewer::AreaPlay {
            id: area_id.to_string(),
            area,
        });
        app.insert_resource(viewer::SharedInstall(std::sync::Arc::new(
            tor_vfs::Install::open(&root).expect("open SWTOR install"),
        )));
        app.insert_resource(viewer::SharedCatalog(std::sync::Arc::new(
            swtor_world::catalog::PrototypeCatalog::with_abilities(&install),
        )));
        app.add_systems(Update, crate::elevators::open);
        app.update();

        let game = app.world().resource::<crate::Game>();
        let went_line = game
            .log
            .iter()
            .find(|l| l.starts_with(&format!("{want_title}: going to ")))
            .cloned();
        if let Some(line) = went_line {
            let chosen_floor = line
                .strip_prefix(&format!("{want_title}: going to "))
                .unwrap();
            let matches_stb = want_floors
                .iter()
                .any(|f| chosen_floor == f || chosen_floor.starts_with(&format!("{f} (")));
            assert!(
                matches_stb,
                "expected openhero::elevators to resolve .stb floor name from {want_floors:?}, got {chosen_floor:?}"
            );
            eprintln!(
                "=== TRACE R3: LIVE ELEVATOR PANELS === area={area_id} panel={target_record} title={want_title:?} -> {line:?}"
            );
            verified_area = Some(area_id);
            break;
        }
    }
    assert!(
        verified_area.is_some(),
        "expected at least one real area elevator panel to resolve .stb floor names via openhero::elevators"
    );
}

#[test]
fn challenger_r1_vendor_buyback_switch_close_and_prefilter_perf() {
    let _state_guard = lock_live_state();
    let mut session = vendor::VendorSession::default();
    let mut inv = inventory_ui::PlayerInventory::default();
    let mut taxis = crate::taxi::Taxis::default();
    taxis.set_credits(50_000);
    let mut purse = super::currencies::Purse::default();

    // 1. Buyback eviction (>12 sold items) and clearing on switching vendors or closing.
    let offer_item = flash_hud::panels::ItemEntry {
        id: vendor::VENDOR_OFFER_ID_BASE | 1,
        name: "Session Vest".into(),
        icon: "icn_chest".into(),
        quality: 3,
        item_rating: 10,
        armor_rating: 40,
        owner_id: super::PLAYER_ID as u32,
        equip_slot: Some(inventory_ui::SLOT_CHEST),
        stack_count: 1,
        is_consumable: false,
        weapon: None,
    };
    session.open = true;
    session.vendor_record = "npc.test.vendor_a".into();
    session.offers = vec![vendor::VendorOffer {
        unique_id: 1,
        ui_id: vendor::VENDOR_OFFER_ID_BASE | 1,
        fqn: "itm.test.session_vest".into(),
        item: offer_item,
        buy_price: 400,
        sell_value: 75,
        currency_prices: Vec::new(),
        armor_type: "Medium Armor".into(),
    }];

    // Buy an item in this session (tracked in bought_this_session), plus sell 13 pre-existing items.
    assert!(session.buy_offer(
        vendor::VENDOR_OFFER_ID_BASE | 1,
        1,
        -1,
        &mut inv,
        &mut taxis,
        &mut purse,
        None,
        None,
    ));
    let bought_id = inv.bag[0].as_ref().unwrap().id;
    assert_eq!(session.bought_this_session.get(&bought_id), Some(&400));

    for i in 0..13 {
        let slot = inv
            .put_in_bag(
                flash_hud::panels::ItemEntry {
                    name: format!("Old Loot {i}"),
                    quality: 2,
                    item_rating: 5,
                    stack_count: 1,
                    ..Default::default()
                },
                Some(&format!("itm.test.old_{i}")),
            )
            .unwrap();
        let id = inv.bag[slot as usize - 1].as_ref().unwrap().id;
        assert!(
            id > 50,
            "runtime item IDs must not collide with 1..=50 slot indices"
        );
        inv.set_item_meta(id, 20, String::new());
        assert!(session.sell_bag_item(id, &mut inv, &mut taxis, &mut purse, None));
    }
    assert_eq!(session.buyback.len(), vendor::MAX_BUYBACK);
    assert_eq!(session.buyback[0].item.name, "Old Loot 12");
    assert!(!session.buyback.iter().any(|b| b.item.name == "Old Loot 0"));

    // Closing the vendor window clears buyback and bought_this_session.
    let thread = flash_hud::HudThread::start(|| Err("headless".into()), 64, 64);
    session.close(&thread);
    assert!(!session.open);
    assert!(session.buyback.is_empty());
    assert!(session.bought_this_session.is_empty());

    // Now that the session closed, selling the previously bought item pays sell_value (75)
    // and enters buyback rather than refunding 400.
    session.open = true;
    let credits_before = taxis.credits();
    assert!(session.sell_bag_item(bought_id, &mut inv, &mut taxis, &mut purse, Some(&thread)));
    assert_eq!(taxis.credits(), credits_before + 75);
    assert_eq!(session.buyback.len(), 1);
    assert_eq!(session.buyback[0].item.name, "Session Vest");

    // Switching to a different vendor via open_npc clears buyback and bought_this_session.
    if let Some(root) = tor_vfs::Install::find() {
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let other_npc = viewer::Npc {
            name: "Other Vendor".into(),
            record: "npc.location.tython.vendor.the_gnarls.vendor_weapons".into(),
            position: [0, 0, 0],
            conversation: None,
            screen_name: Some("Weapons Vendor".into()),
            phased_out: false,
            vendor_packages: vec!["pkg.vendor.tier01.wpn.lightsabers".into()],
            vendor_repair: true,
            encounter: None,
            stands: None,
        };
        session.open_npc(&other_npc, 1, &install, &catalog, taxis.credits(), &thread);
        assert!(session.open);
        assert!(session.buyback.is_empty());
        assert!(session.bought_this_session.is_empty());
        assert!(!session.offers.is_empty());

        // Live vendor stock scan performance: pre-filtering must cap decoded records well below 200k.
        for (pkgs, level) in [
            (vec!["pkg.vendor.tier01.armor.medium".to_string()], 1u8),
            (
                vec!["pkg.vendor.tier01.general.consumable".to_string()],
                1u8,
            ),
            (vec!["pkg.vendor.tier05.armor.heavy".to_string()], 50u8),
        ] {
            let candidates = vendor::prefilter_vendor_fqns(&catalog, &pkgs, level);
            assert!(
                candidates.len() <= 64,
                "prefilter exceeded candidate cap for {pkgs:?}: {}",
                candidates.len()
            );
            let started = std::time::Instant::now();
            let stock = vendor::resolve_stock_for_packages(&install, &catalog, &pkgs, level);
            let elapsed = started.elapsed();
            assert!(
                !stock.is_empty(),
                "expected stock for {pkgs:?} at level {level}"
            );
            assert!(
                elapsed < std::time::Duration::from_secs(2),
                "vendor stock resolve took too long ({elapsed:?}) for {pkgs:?}"
            );
            eprintln!(
                "  perf prefilter {:?} lvl={}: {} candidates -> {} offers in {:.1}ms",
                pkgs,
                level,
                candidates.len(),
                stock.len(),
                elapsed.as_secs_f64() * 1000.0
            );
        }
    }
}

#[test]
fn challenger_r1_adaptive_armor_across_loadouts_and_equip_unequip_sync() {
    let Some(root) = tor_vfs::Install::find() else {
        eprintln!("skipping live adaptive armor probe: no SWTOR install found");
        return;
    };
    let _state_guard = lock_live_state();
    let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);

    let adaptive_fqn = vec!["itm.custom.vanity.origin_story.tython.knight.armor_chest".to_string()];
    let mut ratings_by_class = Vec::new();
    for (label, loadout, disc) in [
        ("Consular (Light)", 4usize, "telekinetics"),
        ("Inquisitor (Light)", 6usize, "deception"),
        ("Smuggler (Medium)", 5usize, "sharpshooter"),
        ("Sentinel (Medium)", 0usize, "combat"),
        ("Guardian (Heavy)", 0usize, "defense"),
        ("Juggernaut (Heavy)", 2usize, "immortal"),
    ] {
        let weight = crate::armory::player_armor_weight(loadout, disc);
        inventory_ui::set_player_armor_weight(weight);
        let res = inventory_ui::items_with_meta_from_records(&install, &catalog, &adaptive_fqn)
            .pop()
            .flatten()
            .expect("resolve adaptive chest");
        assert_eq!(res.armor_type, "Adaptive Armor");
        assert!(res.entry.armor_rating > 0, "{label} rating must be > 0");
        ratings_by_class.push((label, weight, res.entry.armor_rating));
    }
    inventory_ui::set_player_armor_weight(0);

    // Light (Consular == Inquisitor) < Medium (Smuggler == Sentinel) < Heavy (Guardian == Juggernaut).
    assert_eq!(ratings_by_class[0].2, ratings_by_class[1].2);
    assert_eq!(ratings_by_class[2].2, ratings_by_class[3].2);
    assert_eq!(ratings_by_class[4].2, ratings_by_class[5].2);
    assert!(
        ratings_by_class[0].2 < ratings_by_class[2].2
            && ratings_by_class[2].2 < ratings_by_class[4].2,
        "expected Light < Medium < Heavy adaptive ratings: {ratings_by_class:?}"
    );

    // Equip -> unequip -> re-equip updates me.stats.armour accurately.
    let mut inv = inventory_ui::PlayerInventory::default();
    let mut game = crate::config::new_game(false);
    let slot = inv
        .add_item_to_bag(&install, &catalog, &adaptive_fqn[0])
        .expect("add adaptive chest");
    let item_id = inv.bag[(slot as usize) - 1].as_ref().unwrap().id;
    assert!(matches!(
        inv.use_item_by_id(item_id),
        inventory_ui::UseItemOutcome::Equipped { .. }
    ));
    let equipped_rating = inv.total_armor_rating();
    assert!(equipped_rating > 0);
    crate::armory::sync_player_armor(&mut game, equipped_rating, 5);
    let armed_armour = game.world.unit(viewer::PLAYER).unwrap().stats.armour;
    assert!(armed_armour > 0);

    assert!(matches!(
        inv.use_item_by_id(item_id),
        inventory_ui::UseItemOutcome::Unequipped { .. }
    ));
    crate::armory::sync_player_armor(&mut game, inv.total_armor_rating(), 5);
    assert_eq!(game.world.unit(viewer::PLAYER).unwrap().stats.armour, 0);

    assert!(matches!(
        inv.use_item_by_id(item_id),
        inventory_ui::UseItemOutcome::Equipped { .. }
    ));
    crate::armory::sync_player_armor(&mut game, inv.total_armor_rating(), 5);
    assert_eq!(
        game.world.unit(viewer::PLAYER).unwrap().stats.armour,
        armed_armour
    );
}

#[test]
fn challenger_r2_reward_edge_cases_and_headless_grant() {
    let _state_guard = lock_live_state();
    let _credits_guard = CreditsFileGuard::capture();

    // 1. Multi-quantity non-stackable reward (max_stack=1, count=3) with bag_free==2 vs bag_free==3.
    let mut pending = mission_reward::PendingRewards::default();
    let non_stack = mission_reward::ResolvedRewardItem {
        item_id: 0xe000_0000_0000_7777,
        fqn: Some("itm.test.lockbox".into()),
        ui_id: 0x7777,
        name: "Lockbox".into(),
        icon: "icn_box".into(),
        quality: 3,
        count: 3,
        max_stack: 1,
        is_provided: true,
    };
    assert_eq!(non_stack.slots_needed(), 3);
    pending.enqueue(
        mission_reward::PendingReward {
            quest_id: 0xe000_0000_0000_8888,
            ui_id: 0x8888,
            title: "Three Boxes".into(),
            description: String::new(),
            level: 5,
            credits: 100,
            experience: 200,
            image: String::new(),
            light_points: 0,
            dark_points: 0,
            provided_items: vec![non_stack],
            selectable_items: Vec::new(),
        },
        None,
    );

    let mut game = crate::config::new_game(false);
    let mut inv = inventory_ui::PlayerInventory::default();
    let mut purse = super::currencies::Purse::default();
    for slot in inv.bag.iter_mut().take(inv.bag_capacity - 2) {
        *slot = Some(flash_hud::panels::ItemEntry::default());
    }
    assert_eq!(inv.bag_free(), 2);
    assert!(!pending.accept_front(
        0x8888, 0, &mut game, &mut inv, &mut purse, None, None, None, None
    ));
    assert_eq!(pending.queue.len(), 1);
    assert_eq!(inv.bag_free(), 2);

    inv.bag[0] = None;
    assert_eq!(inv.bag_free(), 3);
    assert!(pending.accept_front(
        0x8888, 0, &mut game, &mut inv, &mut purse, None, None, None, None
    ));
    assert!(pending.queue.is_empty());
    assert_eq!(inv.bag_free(), 0);

    // 2. Empty reward (0 XP, 0 credits, 0 items after class filtering) must be dropped.
    let mut empty_reward = mission_reward::PendingReward {
        quest_id: 0xe000_0000_0000_9999,
        ui_id: 0x9999,
        title: "Empty".into(),
        description: String::new(),
        level: 1,
        credits: 0,
        experience: 0,
        image: String::new(),
        light_points: 100,
        dark_points: 0,
        provided_items: Vec::new(),
        selectable_items: Vec::new(),
    };
    assert!(empty_reward.is_empty());
    pending.enqueue(empty_reward.clone(), None);
    assert!(pending.queue.is_empty());
    empty_reward.credits = -10;
    assert!(empty_reward.is_empty());

    if let Some(root) = tor_vfs::Install::find() {
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
        let missions = swtor_world::quests::Missions::load(&install, &catalog, "en-us");
        let class_id = catalog.id_by_name(&install, "class.pc.jedi_knight");
        let player = mission_reward::RewardPlayer {
            class: "jedi_knight".into(),
            advanced: "guardian",
            discipline: "defense",
            level: 50,
            ..Default::default()
        };
        let ctx = player.context(&install, &catalog);
        // Find a real quest item restricted away from jedi_knight, or use live RewardTables
        // on a mission whose items filter out for jedi_knight when credits=0 & xp=0.
        if let Some(m) = missions.iter().find(|m| {
            let items = missions.rewards.items(m.id);
            let lvl = m.level.unwrap_or(1).max(1);
            !items.is_empty()
                && !items.iter().any(|it| {
                    it.is_for(class_id, lvl, |c| {
                        swtor_world::conditions::evaluate_by_id(&install, &catalog, c, &ctx)
                            == Some(true)
                    })
                })
        }) {
            let queued = crate::story::QueuedMissionReward {
                quest_id: m.id,
                title: m.label().to_string(),
                description: String::new(),
                level: m.level.unwrap_or(1).max(1) as u32,
                credits: 0,
                experience: 0,
                image: String::new(),
                light_points: 0,
                dark_points: 0,
            };
            assert!(
                mission_reward::resolve_queued_reward(
                    queued,
                    &missions.rewards,
                    &player,
                    &install,
                    &catalog,
                )
                .is_none(),
                "quest with 0 XP, 0 credits, and 0 post-filter items must resolve to None"
            );
        }

        // 3. FLASH_HUD_ACTIVE == false grants BOTH XP and credits immediately on completion.
        let prev_hud = crate::story::flash_hud_active();
        let _ = crate::story::take_queued_mission_rewards();
        crate::story::set_flash_hud_active(false);
        if let Some(m) = missions.iter().find(|m| {
            !m.hidden
                && m.credits_row.is_some()
                && missions
                    .rewards
                    .experience(m.level.unwrap_or(1).max(1), m.difficulty)
                    > 0
                && crate::story::mission_credits_reward(m, &missions.rewards, 1) > 0
        }) {
            let mut g = crate::config::new_game(false);
            g.player_level = m.level.unwrap_or(1).clamp(1, 50) as u8;
            let xp_before = g.player_xp;
            let lvl_before = g.player_level;
            crate::story::complete_mission_reward(&mut g, m, &missions, (0, 0));
            assert!(crate::story::take_queued_mission_rewards().is_empty());
            assert!(g.player_xp > xp_before || g.player_level > lvl_before);
            assert!(g.log.iter().any(|l| l.contains("credits: +")));
        }
        crate::story::set_flash_hud_active(prev_hud);
    }
}

/// Five real wardrobe looks, from the click in the window to the body the
/// engine spawns: a chest in its own colours, one with a palette and a mixed
/// colour, an item that looks different per class, a helmet shown and
/// hidden, and a lightsaber over an equipped one.
#[test]
fn trace_live_wardrobe_looks_reach_the_body() {
    use super::outfitter::{Outfits, Tint};
    use super::wardrobe_ui::stamp_of;
    use bevy::prelude::*;
    use std::collections::{HashMap, HashSet};
    use swtor_world::wardrobe::Style;

    let Some(root) = tor_vfs::Install::find() else {
        eprintln!("skipping live wardrobe trace: no SWTOR install found");
        return;
    };
    let _state_guard = lock_live_state();
    let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
    let styles = super::wardrobe::read_styles(&install);
    let all = &styles.wardrobe.styles;
    worn_look::install_filter();

    let origin = inventory_ui::origin();
    let class = worn_look::class_id(&install, &catalog, origin);
    assert!(class.is_some(), "class.pc.{origin}");

    let mut app = World::new();
    let mut game = crate::config::new_game(false);
    let mut meshes = Assets::<Mesh>::default();
    let mut materials = Assets::<StandardMaterial>::default();
    let mut images = Assets::<Image>::default();
    let mut sets = HashMap::new();
    let mut clip_names = None;
    let mut library = viewer::materials::Library::with_budget(1 << 30);

    let mut inventory = inventory_ui::PlayerInventory::default();
    let starter = swtor_world::arsenal::starter_weapons(crate::charselect::style()).0;
    inventory.equipped[6] = Some(flash_hud::panels::ItemEntry {
        id: 1,
        name: "Training Lightsaber".into(),
        equip_slot: Some(7),
        ..Default::default()
    });
    inventory.item_records.insert(1, starter.to_string());

    // Dresses the player in what `outfits` shows, through the player filters,
    // and answers its look, its materials with their mean colours, and the
    // weapons the log names.
    type Dressed = (
        fmt_swtor::appearance::Appearance,
        HashMap<AssetId<StandardMaterial>, Option<[u32; 3]>>,
        Vec<String>,
    );
    let mut dress =
        |what: &str, outfits: &Outfits, inventory: &inventory_ui::PlayerInventory| -> Dressed {
            worn_look::set_worn(worn_look::Worn {
                key: inventory_ui::seed_key(),
                parts: outfits.worn(inventory),
                styled: outfits.styled(),
                colours: outfits.shown_colours(),
                hide_helmet: inventory.hide_helmet,
            });
            let name = viewer_bodies::DEFAULT_PLAYER_MODEL;
            let look = viewer_bodies::player_appearance(&install, &catalog, name).unwrap();
            let log = game.log.len();
            let started = std::time::Instant::now();
            let mut queue = bevy::ecs::world::CommandQueue::default();
            let body = viewer_bodies::dress_player(
                &mut Commands::new(&mut queue, &app),
                &mut game,
                &install,
                &catalog,
                &mut sets,
                &mut clip_names,
                &mut library,
                &mut meshes,
                &mut materials,
                &mut images,
                name,
            )
            .unwrap_or_else(|| panic!("{what}: no body"));
            let took = started.elapsed().as_millis();
            queue.apply(&mut app);
            let mut worn = HashMap::new();
            let mut todo = vec![body];
            while let Some(at) = todo.pop() {
                if let Some(children) = app.get::<Children>(at) {
                    todo.extend(children.iter());
                }
                let Some(material) = app.get::<MeshMaterial3d<StandardMaterial>>(at) else {
                    continue;
                };
                assert!(app.get::<Mesh3d>(at).is_some_and(|m| meshes.contains(&m.0)));
                let made = materials.get(&material.0).expect("the material exists");
                let mean = made
                    .base_color_texture
                    .as_ref()
                    .and_then(|t| images.get(t)?.data.as_ref())
                    .map(|data| {
                        let mut sum = [0u64; 3];
                        for px in data.chunks_exact(4) {
                            for c in 0..3 {
                                sum[c] += u64::from(px[c]);
                            }
                        }
                        sum.map(|s| (s / (data.len() as u64 / 4).max(1)) as u32)
                    });
                worn.insert(material.0.id(), mean);
            }
            assert!(!worn.is_empty(), "{what}: nothing drawn");
            let weapons = game.log[log..]
                .iter()
                .filter(|l| l.contains(" weapon "))
                .cloned()
                .collect();
            println!("{what}: dressed in {took} ms, {} materials", worn.len());
            (look, worn, weapons)
        };
    let changed = |a: &Dressed, b: &Dressed| -> Vec<Option<[u32; 3]>> {
        let had: HashSet<_> = a.1.keys().collect();
        b.1.iter()
            .filter(|(id, _)| !had.contains(id))
            .map(|(_, mean)| *mean)
            .collect()
    };
    let pick = |slot: usize, suits: &dyn Fn(&Style) -> bool| -> &Style {
        all.iter()
            .filter(|s| s.fits(slot) && s.source_for(class).is_some() && suits(s))
            .nth(40)
            .or_else(|| {
                all.iter()
                    .find(|s| s.fits(slot) && s.source_for(class).is_some() && suits(s))
            })
            .expect("a style of this kind")
    };
    let hues_of = |s: &Style| s.key.rsplit(':').next().unwrap_or("").to_string();

    // 1. A chest piece with a colour scheme, in its own colours.
    let mut outfits = Outfits::new(vec![0, 100], vec![10]);
    let bare = dress("0 undersuit", &outfits, &inventory);
    let chest = pick(6, &|s| {
        hues_of(s).contains('.') && !hues_of(s).contains("4294967295")
    });
    let source = chest.source_for(class).unwrap();
    println!("1: {} {} {}", source.name, source.record, chest.key);
    outfits.set_style(6, Some(stamp_of(source)), false);
    let original = dress("1 chest as made", &outfits, &inventory);
    let worn = original.0.slot("chest").expect("a chest");
    let own = worn.hues.clone();
    assert_eq!(hues_of(chest), format!("{}.{}", own[0], own[1]));
    assert!(chest.key.starts_with(&format!("chest:{}:", worn.model)));
    println!("   new materials {:?}", changed(&bare, &original));
    // Taking it back undoes the look, and it costs nothing until kept.
    assert_eq!(outfits.pending_cost(1), 10);

    // 2. A palette hue and a mixed colour on its two halves.
    let hue = styles
        .hues
        .iter()
        .find(|h| h.rgb[1] > 150 && h.rgb[0] < 100)
        .unwrap();
    outfits.set_colours(|c| c.tints[6] = [Tint::Palette(hue.id), Tint::Custom([220, 20, 20])]);
    let dyed = dress("2 chest dyed", &outfits, &inventory);
    let worn = dyed.0.slot("chest").unwrap();
    assert_eq!(
        worn.hues,
        vec![hue.id, swtor_world::appearance::custom_hue([220, 20, 20])]
    );
    let repainted = changed(&original, &dyed);
    println!("2: {} {:?}, new materials {repainted:?}", hue.name, hue.rgb);
    assert!(!repainted.is_empty(), "the chest is painted again");
    assert_eq!(dyed.1.len(), original.1.len());
    assert_eq!(outfits.pending_cost(1), 10);
    // Back to its own colours: the same materials as before, none new.
    outfits.set_colours(|c| c.tints[6] = [Tint::Original; 2]);
    let again = dress("2 chest as made again", &outfits, &inventory);
    assert!(changed(&original, &again).is_empty());

    // 3. An item that looks different on another class.
    let (at, mine) = all
        .iter()
        .find_map(|s| {
            let source = s.source_for(class).filter(|f| !f.only.is_empty())?;
            // Not the head or the chest: the other cases use those.
            let slot = (1..6).find(|i| s.fits(*i))?;
            styles
                .wardrobe
                .styles_of(&source.record)
                .any(|o| o.key != s.key)
                .then_some((slot, s))
        })
        .expect("an item with a look per class");
    let source = mine.source_for(class).unwrap();
    outfits.set_style(at, Some(stamp_of(source)), false);
    let per_class = dress("3 per class", &outfits, &inventory);
    let name = worn_look::APP_SLOTS[at];
    let slot = per_class.0.slot(name).expect("the piece is worn");
    println!("3: {} {} {}", source.name, source.record, mine.key);
    assert!(mine.key.starts_with(&format!("{name}:{}:", slot.model)));

    // 4. A helmet, shown and hidden.
    let helmet = pick(0, &|_| true);
    let source = helmet.source_for(class).unwrap();
    println!("4: {} {} {}", source.name, source.record, helmet.key);
    outfits.set_style(0, Some(stamp_of(source)), false);
    let shown = dress("4 helmet", &outfits, &inventory);
    assert!(shown.0.slot("face").is_some());
    inventory.hide_helmet = true;
    let hidden = dress("4 helmet hidden", &outfits, &inventory);
    assert!(hidden.0.slot("face").is_none());
    assert!(!changed(&hidden, &shown).is_empty());

    // 5. A lightsaber's look over the equipped one.
    let saber = pick(7, &|s| {
        s.key.contains("saber")
            && s.source_for(class)
                .is_some_and(|f| f.record.contains("lightsaber"))
    });
    let source = saber.source_for(class).unwrap();
    println!("5: {} {} {}", source.name, source.record, saber.key);
    outfits.set_style(7, Some(stamp_of(source)), false);
    let armed = dress("5 lightsaber", &outfits, &inventory);
    println!("   before {:?}\n   after {:?}", hidden.2, armed.2);
    assert_ne!(armed.2, hidden.2, "the weapon changed");
    let spec = saber.key.rsplit(':').next().unwrap();
    println!("   spec {spec}");
    // Kept, saved and read again, it is the same look.
    let mut credits = 1_000;
    let before = outfits.shown_look();
    assert_eq!(outfits.commit(&mut credits, 1), Some(40));
    let text = super::outfitter::SavedGear::of(&inventory, &outfits).write();
    let saved = super::outfitter::SavedGear::parse(&text).unwrap();
    let mut back = Outfits::new(vec![0, 100], vec![10]);
    saved.restore_outfits(&mut back);
    assert_eq!(back.shown_look(), before);
    assert!(
        text.contains(&format!("id {} ", source.record)) || {
            println!("   {} has no id line", source.record);
            catalog.id_by_name(&install, &source.record).is_some()
        }
    );

    // The starter gear against the look it was made from.
    for (slot, record) in inventory_ui::starter_records(origin, crate::charselect::style()) {
        let fields = inventory_ui::item_fields(&install, &catalog, &record);
        let piece = fields.and_then(|f| {
            let id =
                fmt_swtor::gom::known::ItemRecord::from_fields(&f).appearance_for_class(class)?;
            let (_, ipp) = catalog.fields_and_name_by_id(&install, id).ok()?;
            swtor_world::appearance::item_appearance_slot(&install, &ipp)
        });
        println!(
            "starter {slot} {record}: {:?}",
            piece.map(|p| (p.model, p.material, p.attachments, p.hues))
        );
    }
}
