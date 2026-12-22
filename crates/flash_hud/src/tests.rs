use super::*;
use crate::backends::parse_set_var_and_cache;
use crate::bridge::{group_thousands, key_code_name};

#[test]
fn counts_are_grouped_by_thousands() {
    assert_eq!(group_thousands(1610.0), "1,610");
    assert_eq!(group_thousands(999.0), "999");
    assert_eq!(group_thousands(-1234567.0), "-1,234,567");
}

#[test]
#[ignore]
fn dump_prefs_tree() {
    use ruffle_core::display_object::{
        BoundsMode, DisplayObject, TDisplayObject, TDisplayObjectContainer,
    };
    let root = tor_vfs::Install::find().expect("no SWTOR install found");
    let install = tor_vfs::Install::open(&root).unwrap();
    let mut hud = FlashHud::new(install, 2240, 1260).unwrap();
    let dt = std::time::Duration::from_secs_f64(1.0 / 30.0);
    for _ in 0..150 {
        hud.tick(dt);
        if matches!(hud.stage(), Stage::Ready) {
            break;
        }
    }
    hud.invoke("onChangedPreferencesWindowEnabled", vec![Value::Bool(true)]);
    for _ in 0..15 {
        hud.tick(dt);
    }
    let dock = hud.prefs_dock_state();
    println!("DOCK: {dock:?}");
    hud.tick(dt);
    let mut targets: Vec<(String, f64, f64)> = Vec::new();
    {
        let mut p = hud.player.lock().unwrap();
        p.mutate_with_update_context(|ctx| {
            fn find_scroll<'gc>(d: DisplayObject<'gc>) -> Option<DisplayObject<'gc>> {
                if d.name().is_some_and(|n| *n == *b"mc_pageScrollArea") {
                    return Some(d);
                }
                if let Some(c) = d.as_container() {
                    for ch in c.iter_render_list() {
                        if let Some(found) = find_scroll(ch) {
                            return Some(found);
                        }
                    }
                }
                None
            }
            fn dump<'gc>(
                ctx: &mut ruffle_core::context::UpdateContext<'gc>,
                d: DisplayObject<'gc>,
                depth: usize,
                prefix: &str,
                targets: &mut Vec<(String, f64, f64)>,
            ) {
                let b = d.world_bounds(BoundsMode::Engine);
                let name = d.name().map(|n| n.to_string()).unwrap_or_else(|| "?".into());
                let path = format!("{prefix}.{name}");
                let (bm, hp, fbm) = d.as_movie_clip().map_or((false, false, false), |m| {
                    (m.is_button_mode(ctx), m.has_press_handler(ctx), m.forced_button_mode())
                });
                println!(
                    "{}{} vis={} bm={} hp={} fbm={} bounds=({:.0},{:.0})..({:.0},{:.0})",
                    "  ".repeat(depth),
                    name,
                    d.visible(),
                    bm,
                    hp,
                    fbm,
                    b.x_min.to_pixels(),
                    b.y_min.to_pixels(),
                    b.x_max.to_pixels(),
                    b.y_max.to_pixels()
                );
                if depth == 2 && d.visible() {
                    targets.push((
                        path.clone(),
                        (b.x_min.to_pixels() + b.x_max.to_pixels()) * 0.5,
                        (b.y_min.to_pixels() + b.y_max.to_pixels()) * 0.5,
                    ));
                }
                if depth < 2
                    && let Some(c) = d.as_container()
                {
                    for ch in c.iter_render_list() {
                        dump(ctx, ch, depth + 1, &path, targets);
                    }
                }
            }
            if let Some(scroll) = find_scroll(ctx.stage.into()) {
                let mut chain = Vec::new();
                let mut cur = Some(scroll);
                while let Some(c) = cur {
                    chain.push(c.name().map(|n| n.to_string()).unwrap_or_else(|| "?".into()));
                    cur = c.parent();
                }
                chain.reverse();
                println!("SCROLL CHAIN: {}", chain.join("."));
                println!(
                    "SCROLL masker={:?}",
                    scroll.masker().map(|m| (
                        m.name().map(|n| n.to_string()),
                        m.visible(),
                        m.world_bounds(BoundsMode::Engine)
                    ))
                );
                let mut post_targets: Vec<(String, f64, f64)> = Vec::new();
                if let Some(parent) = scroll.parent() {
                    println!("PARENT: {:?}", parent.name());
                    if let Some(pc) = parent.as_container() {
                        for ch in pc.iter_render_list() {
                            let b = ch.world_bounds(BoundsMode::Engine);
                            let name = ch.name().map(|n| n.to_string()).unwrap_or_else(|| "?".into());
                            let (bm, hp) = ch.as_movie_clip().map_or((false, false), |m| {
                                (m.is_button_mode(ctx), m.has_press_handler(ctx))
                            });
                            println!(
                                "  SIBLING {name} vis={} bm={bm} hp={hp} bounds=({:.0},{:.0})..({:.0},{:.0})",
                                ch.visible(),
                                b.x_min.to_pixels(),
                                b.y_min.to_pixels(),
                                b.x_max.to_pixels(),
                                b.y_max.to_pixels()
                            );
                            if name == "mc_categories" {
                                dump(ctx, ch, 0, "CAT", &mut targets);
                            }
                            if name == "mc_applyButton" || name == "mc_okButton" {
                                post_targets.push((
                                    format!("PARENT.{name}"),
                                    (b.x_min.to_pixels() + b.x_max.to_pixels()) * 0.5,
                                    (b.y_min.to_pixels() + b.y_max.to_pixels()) * 0.5,
                                ));
                            }
                        }
                    }
                }
                dump(ctx, scroll, 0, "", &mut targets);
                targets.extend(post_targets);
            } else {
                println!("mc_pageScrollArea NOT FOUND");
            }
        });
    }
    let _ = hud.take_commands();
    for (path, x, y) in targets {
        hud.mouse(Mouse::Move { x, y });
        hud.tick(dt);
        hud.mouse(Mouse::Down { x, y, right: false });
        hud.tick(dt);
        hud.mouse(Mouse::Up { x, y, right: false });
        hud.tick(dt);
        for (name, args) in hud.take_commands() {
            println!("CLICK {path} ({x:.0},{y:.0}) -> {name} {args:?}");
        }
    }
    for (k, v) in hud.calls() {
        if k.contains("Option") || k.contains("option") {
            println!("CALL {k}: {v}");
        }
    }
}

#[test]
#[ignore]
fn dump_dialog_tree() {
    use ruffle_core::display_object::{
        BoundsMode, DisplayObject, TDisplayObject, TDisplayObjectContainer,
    };
    let root = tor_vfs::Install::find().expect("no SWTOR install found");
    let install = tor_vfs::Install::open(&root).unwrap();
    let mut hud = FlashHud::new(install, 2240, 1260).unwrap();
    let dt = std::time::Duration::from_secs_f64(1.0 / 30.0);
    for _ in 0..150 {
        hud.tick(dt);
        if matches!(hud.stage(), Stage::Ready) {
            break;
        }
    }
    let prev = dialog::DialogState::default();
    let next = dialog::DialogState {
        active: true,
        cnv_type: dialog::ConversationType::Standard,
        player_id: 1.0,
        node_id: 10,
        speaker: "C2-N2".into(),
        subtitle: "Master! Welcome back to the ship!".into(),
        choices: vec![
            dialog::DialogChoice {
                node_id: 11,
                text: "Good to be back.".into(),
                index: 1,
                force_reward: dialog::ForceRewardType::LightSide,
                disabled: false,
                transaction: false,
            },
            dialog::DialogChoice {
                node_id: 12,
                text: "Quiet, droid.".into(),
                index: 2,
                force_reward: dialog::ForceRewardType::DarkSide,
                disabled: false,
                transaction: false,
            },
        ],
        send_immediately: true,
        timer_seconds: 0.0,
        status: dialog::ConversationStatus::ShowingChoices,
        ..dialog::DialogState::default()
    };
    hud.apply_dialog(&prev, &next);
    for _ in 0..15 {
        hud.tick(dt);
    }
    let mut p = hud.player.lock().unwrap();
    p.mutate_with_update_context(|ctx| {
        fn walk<'gc>(d: DisplayObject<'gc>, depth: usize, inside: bool) {
            let name = d
                .name()
                .map(|n| n.to_string())
                .unwrap_or_else(|| "?".into());
            let interesting =
                inside || name == "ConversationSubtitles" || name == "ConversationResponse";
            if interesting {
                let b = d.world_bounds(BoundsMode::Engine);
                let txt = d
                    .as_edit_text()
                    .map(|et| format!(" text={:?} autosize={:?}", et.text(), et.autosize()))
                    .unwrap_or_default();
                println!(
                    "{}{} vis={} alpha={:.2} bounds=({:.0},{:.0})..({:.0},{:.0}){}",
                    "  ".repeat(depth),
                    name,
                    d.visible(),
                    d.alpha(),
                    b.x_min.to_pixels(),
                    b.y_min.to_pixels(),
                    b.x_max.to_pixels(),
                    b.y_max.to_pixels(),
                    txt,
                );
            }
            if depth < 8
                && let Some(c) = d.as_container()
            {
                for ch in c.iter_render_list() {
                    walk(ch, depth + 1, interesting);
                }
            }
        }
        walk(ctx.stage.into(), 0, false);
    });
    drop(p);
    if let Some((w, h, rgba)) = hud.render() {
        let _ = image::save_buffer(
            "/tmp/dialog_check.png",
            &rgba,
            w,
            h,
            image::ColorType::Rgba8,
        );
        println!("SAVED /tmp/dialog_check.png ({w}x{h})");
    }
}

#[test]
fn key_code_names_cover_unbound_and_basic_keys() {
    assert_eq!(key_code_name(0), "");
    assert_eq!(key_code_name(0x31), "1");
    assert_eq!(key_code_name(0x41), "A");
    assert_eq!(key_code_name(0x70), "F1");
    assert_eq!(key_code_name(0xBD), "-");
    assert_eq!(key_code_name(0xBB), "=");
}

#[test]
fn parse_set_var_and_cache_handles_number_boolean_and_string() {
    assert_eq!(
        parse_set_var_and_cache("_root.foo.bar;;number;;42.5"),
        Some(("_root.foo.bar".into(), Value::Number(42.5)))
    );
    assert_eq!(
        parse_set_var_and_cache("as.Vars.flag;;boolean;;true"),
        Some(("as.Vars.flag".into(), Value::Bool(true)))
    );
    assert_eq!(
        parse_set_var_and_cache("_root.lang;;string;;en-us"),
        Some(("_root.lang".into(), Value::String("en-us".into())))
    );
    assert_eq!(parse_set_var_and_cache("missing_delimiters"), None);
    assert_eq!(parse_set_var_and_cache(";;number;;1"), None);
}

#[test]
#[ignore]
fn trace_compiled_flash_hud_vertical_pipeline() {
    let root = tor_vfs::Install::find().expect("no SWTOR install found");
    let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
    let t0 = std::time::Instant::now();
    let mut hud = FlashHud::new(install, 1920, 1080).expect("boot FlashHud");
    let dt = std::time::Duration::from_secs_f64(1.0 / 30.0);
    let mut boot_ticks = 0usize;
    for _ in 0..200 {
        hud.tick(dt);
        boot_ticks += 1;
        if matches!(hud.stage(), Stage::Ready) {
            break;
        }
    }
    assert!(
        matches!(hud.stage(), Stage::Ready),
        "FlashHud did not reach Stage::Ready within 200 ticks"
    );
    eprintln!(
        "=== COMPILED ENGINE TRACE: Stage::Ready in {:.1} ms ({boot_ticks} ticks) ===",
        t0.elapsed().as_secs_f64() * 1000.0
    );

    // Seed player identity, credits, and a real ability, then open Character Sheet.
    hud.invoke("setPlayerId", vec![Value::Number(1.0)]);
    hud.invoke("setPlayerName", vec![Value::String("HERO".into())]);
    hud.invoke("setPlayerLevel", vec![Value::Number(1.0)]);
    hud.invoke(
        "setPlayerClass",
        vec![Value::String("Jedi Consular".into())],
    );
    hud.invoke(
        "setPlayerMoney",
        vec![Value::String("10,000".into()), Value::Number(10_000.0)],
    );
    hud.set_ability(
        1,
        crate::game::Ability {
            icon: "whirling_blow".into(),
            name: "Blade Storm".into(),
            description: "Strikes the target with a telekinetic blade storm.".into(),
            level: 1,
            damage_type: "Energy".into(),
            gcd: 1.5,
            cooldown: 12.0,
            cooldown_charge: 0.0,
            range_min: 0.0,
            range_max: 1.0,
            energy_cost: 0.0,
            force_cost: 0.0,
            action_point_cost: 0.0,
            is_passive: false,
            cast_time: 0.0,
            channel_time: 0.0,
            is_modal: false,
            is_auto_cast: false,
            on_equip: String::new(),
            has_effect_proc_visuals: false,
        },
    );
    hud.invoke(
        "onChangedQuickSlot",
        vec![
            Value::Number(1.0),
            Value::Number(1.0),
            Value::Number(1.0),
            Value::Number(0.0),
            Value::Bool(false),
            Value::Number(1.0),
            Value::Number(0.0),
            Value::Number(0.0),
            Value::Number(0.0),
            Value::Number(0.0),
            Value::Number(1.0),
            Value::Bool(false),
            Value::Bool(false),
            Value::Number(1.0),
        ],
    );

    let cs_start = std::time::Instant::now();
    hud.invoke("onChangedCharacterSheetEnabled", vec![Value::Bool(true)]);
    let mut saw_activate_vr = None;
    let mut cs_rect = None;
    let mut cs_ticks = 0usize;
    for _ in 0..45 {
        hud.tick(dt);
        cs_ticks += 1;
        for (cmd, args) in hud.take_commands() {
            if cmd == "cmdActivateVirtualRoom" {
                saw_activate_vr = Some(args);
            }
        }
        let dock = hud.prefs_dock_state();
        if dock.char_sheet_open && dock.char_sheet_rect.is_some() {
            cs_rect = dock.char_sheet_rect;
            if saw_activate_vr.is_some() {
                break;
            }
        }
    }
    let cs_ms = cs_start.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "=== COMPILED ENGINE TRACE: CharacterSheet opened in {cs_ms:.1} ms ({cs_ticks} ticks) | cmdActivateVirtualRoom={saw_activate_vr:?} | char_sheet_rect={cs_rect:?} ==="
    );
    if cs_rect.is_none() {
        for el in hud.inspect_ui(Some("char")).into_iter().take(15) {
            eprintln!("  UI: {el:?}");
        }
    }
    assert!(
        cs_rect.is_some(),
        "CharacterSheet did not become visible with valid bounds"
    );
    assert!(
        saw_activate_vr.is_some(),
        "SWTORVirtualRoom did not emit cmdActivateVirtualRoom"
    );
    // Advance 10 more frames so child panels (`bwaui_panel_gear`, `bwaui_panel_inventory`)
    // complete their `setupSlotValues` initialization.
    for _ in 0..10 {
        hud.tick(dt);
    }
    let calls = hud.calls();
    for expected in [
        "getsAbilityName",
        "getsAbilityIcon",
        "getsActiveEraDetails",
        "getsPlayerEquipmentSlots",
        "cmdActivateVirtualRoom",
    ] {
        let count = calls
            .iter()
            .find(|(k, _)| k == expected)
            .map_or(0, |(_, c)| *c);
        eprintln!("  ExternalInterface call count: {expected} = {count}");
        assert!(
            count > 0,
            "expected live ui_hud.swf to call {expected} during vertical pipeline trace"
        );
    }
}

/// Prints the clips named in `OPENHERO_DUMP_CLIPS` (comma separated, default
/// the sheet's loadout button) after the character sheet opens: every
/// child's matrix and its own-space bounds, to compare with the symbols'
/// authored layout.
#[test]
#[ignore]
fn dump_clik_button_layout() {
    use ruffle_core::display_object::{
        BoundsMode, DisplayObject, TDisplayObject, TDisplayObjectContainer,
    };
    let root = tor_vfs::Install::find().expect("no SWTOR install found");
    let install = tor_vfs::Install::open(&root).unwrap();
    let mut hud = FlashHud::new(install, 1920, 1080).unwrap();
    let dt = std::time::Duration::from_secs_f64(1.0 / 30.0);
    for _ in 0..200 {
        hud.tick(dt);
        if matches!(hud.stage(), Stage::Ready) {
            break;
        }
    }
    hud.invoke("setPlayerName", vec![Value::String("Hero".into())]);
    hud.invoke("onChangedCharacterSheetEnabled", vec![Value::Bool(true)]);
    for _ in 0..60 {
        hud.tick(dt);
    }
    let names: Vec<String> = std::env::var("OPENHERO_DUMP_CLIPS")
        .unwrap_or_else(|_| "btnLoadouts".into())
        .split(',')
        .map(|s| s.to_string())
        .collect();
    let mut found_paths: Vec<String> = Vec::new();
    let mut p = hud.player.lock().unwrap();
    p.mutate_with_update_context(|_ctx| {
        fn show<'gc>(d: DisplayObject<'gc>, depth: usize) {
            let m = d.base().matrix();
            let b = d.bounds(BoundsMode::Script);
            let name = d.name().map(|n| n.to_string()).unwrap_or_else(|| "?".into());
            let grid = d.scaling_grid();
            let extra = d
                .as_edit_text()
                .map(|t| format!(" text={:?}", t.text().to_string()))
                .unwrap_or_default()
                + &if grid.is_valid() && grid.width().get() > 0 {
                    format!(
                        " grid=({:.1},{:.1})..({:.1},{:.1})",
                        grid.x_min.to_pixels(),
                        grid.y_min.to_pixels(),
                        grid.x_max.to_pixels(),
                        grid.y_max.to_pixels()
                    )
                } else {
                    String::new()
                };
            println!(
                "{}{name} id={} vis={} m=[{:.3} {:e} {:e} {:.3} {:.1} {:.1}] own=({:.1},{:.1})..({:.1},{:.1}){extra}",
                "  ".repeat(depth),
                d.id(),
                d.visible(),
                m.a,
                m.b,
                m.c,
                m.d,
                m.tx.to_pixels(),
                m.ty.to_pixels(),
                b.x_min.to_pixels(),
                b.y_min.to_pixels(),
                b.x_max.to_pixels(),
                b.y_max.to_pixels()
            );
            if depth < 3
                && let Some(c) = d.as_container()
            {
                for ch in c.iter_render_list() {
                    show(ch, depth + 1);
                }
            }
        }
        fn find<'gc>(
            d: DisplayObject<'gc>,
            names: &[String],
            path: &str,
            hits: &mut Vec<String>,
        ) {
            let name = d.name().map(|n| n.to_string()).unwrap_or_default();
            let path = format!("{path}.{name}");
            if names.iter().any(|n| *n == name) && hits.len() < 12 {
                println!("== {path} ({})", d.path());
                hits.push(d.path().to_string());
                show(d, 0);
                return;
            }
            if let Some(c) = d.as_container() {
                for ch in c.iter_render_list() {
                    find(ch, names, &path, hits);
                }
            }
        }
        find(_ctx.stage.into(), &names, "", &mut found_paths);
    });
    drop(p);
    for path in found_paths {
        let path = path.replacen("_level0", "_root", 1);
        for (sub, name) in [
            ("", "__width"),
            ("", "_width"),
            ("", "_xscale"),
            ("", "_autoSize"),
            ("", "sizeIsInvalid"),
            (".textField", "textWidth"),
            (".textField", "_x"),
            (".textField", "_width"),
            (".textField", "_xscale"),
            (".textField", "autoSize"),
            (".constraints.elements.0.metrics", "left"),
            (".constraints.elements.0.metrics", "right"),
            (".constraints.elements.0.metrics", "xscale"),
        ] {
            println!(
                "  {sub}.{name} = {:?}",
                hud.get(&format!("{path}{sub}"), name)
            );
        }
    }
}

/// Starts a 5.5 s cast on the player's frame and prints every clip whose
/// name has `castbar`/`CastBar` in it with its visibility, the chain of its
/// parents' visibility, and where it sits; saves a picture to
/// `OPENHERO_CAST_PNG` (default `cast_check.png`).
#[test]
#[ignore]
fn dump_player_cast_bar() {
    use ruffle_core::display_object::{DisplayObject, TDisplayObject, TDisplayObjectContainer};
    let root = tor_vfs::Install::find().expect("no SWTOR install found");
    let install = tor_vfs::Install::open(&root).unwrap();
    let mut hud = FlashHud::new(install, 1280, 720).unwrap();
    let dt = std::time::Duration::from_secs_f64(1.0 / 30.0);
    let mut seen = false;
    for i in 0..360 {
        hud.tick(dt);
        let w = "_global.as.UI.Managers.CharacterDataManager.m_characterDataManagerInstance.m_playerCastBar";
        let mc = hud.get(w, "m_movieClip");
        let here = mc.as_deref().is_some_and(|v| v.contains("resolves"));
        if here != seen || (i % 60 == 0) {
            println!(
                "TICK {i}: mc={mc:?} parent={:?} pdepthvar={:?} main={:?} ctl1={:?}",
                hud.get(&format!("{w}.m_movieClip._parent"), "_name"),
                hud.get(&format!("{w}.m_movieClip"), "_visible"),
                hud.get(w, "m_mainDepth"),
                hud.get(&format!("{w}.m_movieClip._parent._parent"), "_name"),
            );
            for prop in ["_visible", "_x", "_y", "_alpha", "_xscale", "_target"] {
                println!(
                    "   parent.{prop} = {:?}",
                    hud.get(&format!("{w}.m_movieClip._parent"), prop)
                );
            }
            seen = here;
        }
    }
    hud.invoke_function("setPlayerId", vec![Value::Number(1.0)]);
    hud.invoke(
        "setCharacterName",
        vec![Value::Number(1.0), Value::String("Hero".into())],
    );
    for _ in 0..10 {
        hud.tick(dt);
    }
    hud.invoke(
        "setCharacterCast",
        vec![
            Value::Number(1.0),
            Value::Number(999_001.0),
            Value::String("Dynamic Signal Jammer".into()),
            Value::String(String::new()),
            Value::Number(5.5),
            Value::Number(0.0),
            Value::Bool(false),
        ],
    );
    // In real time, as the game's HUD thread ticks.
    let cd = "_global.as.UI.Managers.CharacterDataManager.m_characterDataManagerInstance.m_playerCastBar.m_characterData";
    for k in 0..30 {
        std::thread::sleep(dt);
        hud.tick(dt);
        if k < 4 || k % 10 == 0 {
            println!(
                "RT {k}: remaining={:?} casting={:?} prev={:?}",
                hud.get(cd, "m_castTimeRemaining"),
                hud.get(cd, "m_castingID"),
                hud.get(
                    "_global.as.Event.OnTickCallBackManager.m_onTickCallBackManager",
                    "m_previousTime"
                )
            );
        }
    }
    let mut p = hud.player.lock().unwrap();
    p.mutate_with_update_context(|ctx| {
        fn walk<'gc>(d: DisplayObject<'gc>, chain: &str) {
            let name = d.name().map(|n| n.to_string()).unwrap_or_default();
            let here = format!(
                "{chain}/{name}{}",
                if d.visible() { "" } else { "(hidden)" }
            );
            if name.to_ascii_lowercase().contains("castbar") {
                let m = d.local_to_global_matrix();
                println!(
                    "{here} alpha={:.2} at=({:.0},{:.0})",
                    d.alpha(),
                    m.tx.to_pixels(),
                    m.ty.to_pixels()
                );
            }
            if let Some(c) = d.as_container() {
                for ch in c.iter_render_list() {
                    walk(ch, &here);
                }
            }
        }
        walk(ctx.stage.into(), "");
        // Every child of the root with its depth.
        if let Some(root) = ctx.stage.root_clip()
            && let Some(c) = root.as_container()
        {
            for ch in c.iter_render_list() {
                println!(
                    "ROOT {} depth={} vis={}",
                    ch.name().map(|n| n.to_string()).unwrap_or_default(),
                    ch.depth(),
                    ch.visible()
                );
            }
        }
    });
    drop(p);
    let m = "_global.as.UI.Managers.CharacterDataManager.m_characterDataManagerInstance";
    for (path, name) in [
        (m, "m_playerCastBar"),
        (m, "m_castBarsMap"),
        (m, "m_targetCastBar"),
        (
            "_global.as.UI.Managers.CharacterDataManager.m_characterDataManagerInstance.m_castBarsMap",
            "0",
        ),
        (
            "_global.as.UI.Managers.CharacterDataManager.m_characterDataManagerInstance.m_castBarsMap",
            "1",
        ),
    ] {
        println!("AS {path}.{name} = {:?}", hud.get(path, name));
    }
    for bar in ["m_playerCastBar", "m_targetCastBar"] {
        let path = format!("{m}.{bar}");
        for name in [
            "m_Id",
            "m_isShown",
            "m_loaded",
            "m_loading",
            "m_visible",
            "m_enabled",
            "m_characterData",
            "m_movieClip",
            "m_filterTypes",
            "m_depth",
            "m_depthContainerID",
            "m_windowDepth",
            "m_layerDepth",
            "m_mainDepth",
        ] {
            println!("AS {bar}.{name} = {:?}", hud.get(&path, name));
        }
    }
    for (path, names) in [
        (
            "_level0.CastBarContainer0",
            &[
                "_visible", "_x", "_y", "_alpha", "_parent", "_name", "_width",
            ][..],
        ),
        (
            "_level0.CastBarContainer0.CastBarContainer",
            &["_visible", "_x", "_y", "_alpha"][..],
        ),
        (
            "_level0.CastBarContainer0.CastBarContainer.mc_castBar",
            &["_visible", "_alpha", "_x", "_y"][..],
        ),
        (
            "_global.as.UI.Managers.CharacterDataManager.m_characterDataManagerInstance.m_playerCastBar.m_characterData",
            &[
                "m_castingID",
                "m_castTime",
                "m_castTimeRemaining",
                "m_id",
                "m_castName",
            ][..],
        ),
        (
            "_global.as.UI.Managers.CharacterDataManager.m_characterDataManagerInstance.m_playerCastBar.m_castBar",
            &[
                "m_castingID",
                "m_castTime",
                "m_castTimeRemaining",
                "m_isChannelled",
                "visible",
                "m_castName",
            ][..],
        ),
    ] {
        for name in names {
            println!("AS {path}.{name} = {:?}", hud.get(path, name));
        }
    }
    if let Some((w, h, rgba)) = hud.render() {
        let out = std::env::var("OPENHERO_CAST_PNG").unwrap_or_else(|_| "cast_check.png".into());
        let _ = image::save_buffer(&out, &rgba, w, h, image::ColorType::Rgba8);
        println!("SAVED {out} ({w}x{h})");
    }
}

#[test]
#[ignore]
fn trace_game_options_save_buttons() {
    let root = tor_vfs::Install::find().expect("no SWTOR install found");
    let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
    let mut hud = FlashHud::new(install, 1920, 1080).expect("boot FlashHud");
    let dt = std::time::Duration::from_secs_f64(1.0 / 30.0);
    for _ in 0..200 {
        hud.tick(dt);
        if matches!(hud.stage(), Stage::Ready) {
            break;
        }
    }
    assert!(matches!(hud.stage(), Stage::Ready));

    let go_path = "_global.as.UI.Window.GameOptionsWindow.GameOptions.m_gameOptions";
    hud.invoke("onChangedGameOptionsEnabled", vec![Value::Bool(true)]);
    let mut injected = false;
    for _ in 0..60 {
        hud.tick(dt);
        if hud
            .get(
                "_global.as.UI.Window.GameOptionsWindow.GameOptions.m_gameOptions.m_movieClip",
                "__openhero_save_injected",
            )
            .as_deref()
            == Some("Bool(true)")
        {
            injected = true;
            break;
        }
    }
    if !injected {
        eprintln!(
            "diag: m_gameOptions={:?} m_loaded={:?} m_movieClip={:?} mc_cancelBtn={:?} mc_saveGameBtn={:?}",
            hud.get("_global.as.UI.Window.GameOptionsWindow.GameOptions", "m_gameOptions"),
            hud.get(go_path, "m_loaded"),
            hud.get(go_path, "m_movieClip"),
            hud.get(&format!("{go_path}.m_movieClip"), "mc_cancelBtn"),
            hud.get(&format!("{go_path}.m_movieClip"), "mc_saveGameBtn"),
        );
        for el in hud.inspect_ui(Some("cancel")).into_iter().take(10) {
            eprintln!("  UI cancel: {el:?}");
        }
    }
    assert!(injected, "GameOptions save/load buttons were not injected");

    // Advance one tick for layout/text rendering to settle.
    hud.tick(dt);
    let save_elements = hud.inspect_ui(Some("mc_saveGameBtn"));
    let load_elements = hud.inspect_ui(Some("mc_loadGameBtn"));
    assert!(
        save_elements
            .iter()
            .any(|el| el.text.as_deref().is_some_and(|t| t.contains("SAVE GAME"))),
        "SAVE GAME text not found in mc_saveGameBtn: {save_elements:?}"
    );
    assert!(
        load_elements
            .iter()
            .any(|el| el.text.as_deref().is_some_and(|t| t.contains("LOAD GAME"))),
        "LOAD GAME text not found in mc_loadGameBtn: {load_elements:?}"
    );

    fn as_num(hud: &mut FlashHud, path: &str, prop: &str) -> f64 {
        let raw = hud
            .get(path, prop)
            .unwrap_or_else(|| panic!("expected value for {path}.{prop}"));
        let inner = raw
            .strip_prefix("Number(")
            .and_then(|s| s.strip_suffix(')'))
            .unwrap_or(&raw);
        inner
            .parse::<f64>()
            .unwrap_or_else(|e| panic!("expected number for {path}.{prop}, got {raw:?}: {e}"))
    }
    let mc_base = "_global.as.UI.Window.GameOptionsWindow.GameOptions.m_gameOptions.m_movieClip";
    let save_y = as_num(&mut hud, &format!("{mc_base}.mc_saveGameBtn"), "_y");
    let load_y = as_num(&mut hud, &format!("{mc_base}.mc_loadGameBtn"), "_y");
    let cancel_y = as_num(&mut hud, &format!("{mc_base}.mc_cancelBtn"), "_y");
    let cancel_h = as_num(&mut hud, &format!("{mc_base}.mc_cancelBtn"), "_height");
    let bg_h = as_num(&mut hud, &format!("{go_path}.m_backgroundMC"), "_height");
    assert!(
        save_y < load_y && load_y < cancel_y,
        "unexpected vertical order: save_y={save_y}, load_y={load_y}, cancel_y={cancel_y}"
    );
    assert!(
        bg_h >= cancel_y + cancel_h,
        "background height {bg_h} too small for cancel_y={cancel_y} + cancel_h={cancel_h}"
    );

    let _ = hud.take_commands();
    hud.call(&format!("{go_path}.m_saveGameBtn"), "onRelease", vec![]);
    hud.call(&format!("{go_path}.m_loadGameBtn"), "onRelease", vec![]);
    let cmds = hud.take_commands();
    assert!(
        cmds.iter().any(|(c, a)| c == "cmdOpenHeroSaveMenu" && a == &[Value::String("save".into())]),
        "missing cmdOpenHeroSaveMenu(save) in {cmds:?}"
    );
    assert!(
        cmds.iter().any(|(c, a)| c == "cmdOpenHeroSaveMenu" && a == &[Value::String("load".into())]),
        "missing cmdOpenHeroSaveMenu(load) in {cmds:?}"
    );

    // Close and reopen GameOptions to confirm buttons persist without duplication.
    hud.invoke("onChangedGameOptionsEnabled", vec![Value::Bool(false)]);
    for _ in 0..5 {
        hud.tick(dt);
    }
    hud.invoke("onChangedGameOptionsEnabled", vec![Value::Bool(true)]);
    for _ in 0..10 {
        hud.tick(dt);
    }
    let save_y2 = as_num(&mut hud, &format!("{mc_base}.mc_saveGameBtn"), "_y");
    let load_y2 = as_num(&mut hud, &format!("{mc_base}.mc_loadGameBtn"), "_y");
    let cancel_y2 = as_num(&mut hud, &format!("{mc_base}.mc_cancelBtn"), "_y");
    let bg_h2 = as_num(&mut hud, &format!("{go_path}.m_backgroundMC"), "_height");
    assert_eq!(save_y, save_y2);
    assert_eq!(load_y, load_y2);
    assert_eq!(cancel_y, cancel_y2);
    assert_eq!(bg_h, bg_h2);
}
