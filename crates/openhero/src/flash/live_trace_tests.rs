use super::*;
use flash_hud::Value;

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
