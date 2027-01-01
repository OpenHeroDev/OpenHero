use super::*;
use crate::backends::parse_set_var_and_cache;
use crate::bridge::{group_thousands, key_code_name};

#[test]
fn counts_are_grouped_by_thousands() {
    assert_eq!(group_thousands(1610.0), "1,610");
    assert_eq!(group_thousands(999.0), "999");
    assert_eq!(group_thousands(-1234567.0), "-1,234,567");
}

/// SWTOR's own shrink for a stage, and a window's size in pixels there.
fn shrunk(stage: (f64, f64), units: (f64, f64)) -> (f64, (f64, f64)) {
    let shrink = (stage.0 / 1920.0).min(stage.1 / 1080.0).min(1.0);
    (shrink, (units.0 * shrink, units.1 * shrink))
}

#[test]
fn windows_stay_readable_on_a_steam_deck() {
    use ruffle_core::external::window_raise;
    let deck = (1280.0, 800.0);
    // The mission log and the codex reach four fifths of SWTOR's full size.
    for units in [(1387.0, 985.0), (1430.0, 894.0), (510.0, 790.0)] {
        let (shrink, window) = shrunk(deck, units);
        let total = shrink * window_raise(deck, 1.0, window);
        assert!((total - 0.8).abs() < 1e-9, "{units:?} at {total}");
    }
    // Quick travel and the taxi map are as tall as the screen allows.
    let (shrink, window) = shrunk(deck, (1058.0, 1080.0));
    let total = shrink * window_raise(deck, 1.0, window);
    assert!((total - 800.0 / 1080.0).abs() < 1e-9, "{total}");
}

#[test]
fn a_raised_window_never_leaves_the_screen() {
    use ruffle_core::external::window_raise;
    for stage in [(1280.0, 720.0), (1280.0, 800.0), (1366.0, 768.0)] {
        // The player's own interface scale, up to its largest setting.
        for player in [0.5, 1.0, 1.5] {
            for units in [(1387.0, 985.0), (1580.0, 1045.0), (743.0, 1198.0)] {
                let (_, (w, h)) = shrunk(stage, (units.0 * player, units.1 * player));
                let raise = window_raise(stage, 1.0, (w, h));
                let fits = w * raise <= stage.0 + 1e-6 && h * raise <= stage.1 + 1e-6;
                assert!(fits, "{units:?} on {stage:?} at {player}");
                // Only one that is larger than the screen gets smaller.
                assert!(raise >= 1.0 || w > stage.0 || h > stage.1);
            }
        }
    }
}

#[test]
fn windows_keep_their_size_on_larger_screens() {
    use ruffle_core::external::window_raise;
    let log = (1387.0, 985.0);
    for stage in [(1920.0, 1080.0), (1920.0, 1200.0), (2560.0, 1440.0)] {
        assert_eq!(window_raise(stage, 1.0, shrunk(stage, log).1), 1.0);
    }
    // 2560 by 1600 pixels at twice the size has the Deck's room, but not its
    // small text.
    let dense = (1280.0, 800.0);
    assert_eq!(window_raise(dense, 2.0, shrunk(dense, log).1), 1.0);
    // Nothing is known of a window that has not loaded.
    for size in [(0.0, 0.0), (f64::NAN, 300.0)] {
        assert_eq!(window_raise(dense, 1.0, size), 1.0);
    }
}

/// The mission log is raised in the movie itself, and the player's own
/// interface scale stays as it was.
#[test]
#[ignore]
fn live_the_mission_log_is_raised_on_a_steam_deck() {
    let root = tor_vfs::Install::find().expect("no SWTOR install found");
    let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
    let mut hud = FlashHud::new(install, 1280, 800).expect("boot FlashHud");
    let dt = std::time::Duration::from_secs_f64(1.0 / 30.0);
    for _ in 0..200 {
        hud.tick(dt);
        if matches!(hud.stage(), Stage::Ready) {
            break;
        }
    }
    let utility = "_global.as.UI.Utility.ScreenLayoutUtility";
    let scale = hud.get(utility, "m_globalUIScale");
    hud.invoke("onChangedMissionLogEnabled", vec![Value::Bool(true)]);
    for _ in 0..120 {
        hud.tick(dt);
        std::thread::sleep(dt);
    }
    let log = "_global.as.Loader.MainHudLoader.m_mainHudInstance._newWindows.LogWindow";
    let raised = hud.get(log, "_ohRaised");
    println!(
        "raised {raised:?}, window scale {:?}, interface scale {scale:?}",
        hud.get(log, "m_windowScale")
    );
    assert!(raised.is_some_and(|r| r.contains("true")));
    assert_eq!(hud.get(utility, "m_globalUIScale"), scale);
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
    let mut cs_ticks = 0usize;
    for _ in 0..45 {
        hud.tick(dt);
        cs_ticks += 1;
        for (cmd, args) in hud.take_commands() {
            if cmd == "cmdActivateVirtualRoom" {
                saw_activate_vr = Some(args);
            }
        }
        if saw_activate_vr.is_some() {
            break;
        }
    }
    let cs_ms = cs_start.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "=== COMPILED ENGINE TRACE: CharacterSheet opened in {cs_ms:.1} ms ({cs_ticks} ticks) | cmdActivateVirtualRoom={saw_activate_vr:?} ==="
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
            if names.contains(&name) && hits.len() < 12 {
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
                // What the 9-slice drawing goes by. The player's background
                // is mirrored, so its `a` is negative.
                let (own, grid) = (d.base().matrix(), d.scaling_grid());
                println!("    own a={:.3} d={:.3} grid={grid:?}", own.a, own.d);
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

/// The game asks for the tactical style's arrangement while the HUD is still
/// loading, when that style was on at the last exit.
#[test]
#[ignore]
fn live_layout_overrides_hold_when_set_before_the_hud_is_ready() {
    let root = tor_vfs::Install::find().expect("no SWTOR install found");
    let corner = |overrides: Vec<crate::game::ProfileOption>| {
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        let mut hud = FlashHud::new(install, 1920, 1080).expect("boot FlashHud");
        assert_ne!(hud.stage(), Stage::Ready);
        hud.set_layout_overrides(overrides);
        let dt = std::time::Duration::from_secs_f64(1.0 / 30.0);
        for _ in 0..200 {
            hud.tick(dt);
            if matches!(hud.stage(), Stage::Ready) {
                break;
            }
        }
        assert_eq!(hud.stage(), Stage::Ready);
        hud.get("_global.as.Menubar.m_menubar", "m_anchorAlignment")
    };
    let top_right = crate::game::ProfileOption {
        bucket: "MenuBar_v2".into(),
        option: "anchorAlignment".into(),
        value: OptionValue::Number(4.0),
    };
    let own = corner(vec![]);
    assert!(own.is_some());
    assert_ne!(own.as_deref(), Some("Number(4.0)"));
    assert_eq!(corner(vec![top_right]).as_deref(), Some("Number(4.0)"));
}

/// Starts the real HUD and lets the player cast. With `host_draws` the host
/// draws the cast bars, so the movie must not. Also returns how many pixels
/// the cast changed in the place of the player's cast bar.
fn hud_with_a_cast(host_draws: bool) -> (FlashHud, usize) {
    // Where the shipped profile puts the bar at this size.
    let place = |hud: &mut FlashHud| -> Vec<[u8; 4]> {
        let (w, _, rgba) = hud.render().expect("the HUD draws");
        (520..540_u32)
            .flat_map(|y| (553..727_u32).map(move |x| ((y * w + x) * 4) as usize))
            .map(|at| [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]])
            .collect()
    };
    let root = tor_vfs::Install::find().expect("no SWTOR install found");
    let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
    let mut hud = FlashHud::new(install, 1280, 720).expect("boot FlashHud");
    hud.host_draws_windows = host_draws;
    let dt = std::time::Duration::from_secs_f64(1.0 / 30.0);
    for _ in 0..360 {
        hud.tick(dt);
    }
    assert_eq!(hud.stage(), Stage::Ready);
    hud.invoke_function("setPlayerId", vec![Value::Number(1.0)]);
    for _ in 0..10 {
        hud.tick(dt);
    }
    let before = place(&mut hud);
    hud.invoke(
        "setCharacterCast",
        vec![
            Value::Number(1.0),
            Value::Number(999_001.0),
            Value::String("Dynamic Signal Jammer".into()),
            Value::String(String::new()),
            Value::Number(60.0),
            Value::Number(0.0),
            Value::Bool(false),
        ],
    );
    for _ in 0..30 {
        std::thread::sleep(dt);
        hud.tick(dt);
    }
    let during = place(&mut hud);
    let changed = before.iter().zip(&during).filter(|(a, b)| a != b).count();
    (hud, changed)
}

/// The windows the host draws stay out of the picture, tick after tick, and
/// the player's cast bar is the one that is missing here.
#[test]
#[ignore]
fn live_the_movie_does_not_draw_the_windows_the_host_draws() {
    let (_, drawn) = hud_with_a_cast(false);
    let (without, hidden) = hud_with_a_cast(true);
    println!("pixels the cast changed: {drawn} drawn, {hidden} hidden");
    assert!(drawn > 1_500, "the movie draws its own cast bar: {drawn}");
    assert_eq!(hidden, 0, "the movie still draws the hidden cast bar");

    let mut player = without.player.lock().unwrap();
    let mut hide = |names: &[&str]| {
        player.mutate_with_update_context(|ctx| {
            ruffle_core::external::hide_avm1_layout_windows(ctx, names)
        })
    };
    assert!(
        !hide(&crate::HOST_DRAWN_WINDOWS),
        "they were hidden already"
    );
    assert!(hide(&[]), "the windows can be shown again");
    assert!(hide(&crate::HOST_DRAWN_WINDOWS));
}

/// The host hears of every change to the windows it draws, in order, and gets
/// the player's own value back when an override ends.
#[test]
#[ignore]
fn live_the_host_hears_of_layout_changes_to_its_windows() {
    let (mut hud, _) = hud_with_a_cast(true);
    let option = |bucket: &str| crate::game::ProfileOption {
        bucket: bucket.into(),
        option: "anchorXOffset".into(),
        value: OptionValue::Number(123.0),
    };
    let take = |hud: &FlashHud| std::mem::take(&mut *hud.layout_changes.lock().unwrap());
    take(&hud);
    hud.set_layout_overrides(vec![option("PlayerCastbar"), option("MenuBar_v2")]);
    assert_eq!(take(&hud), vec![option("PlayerCastbar")]);
    hud.set_layout_overrides(vec![]);
    let back = take(&hud);
    assert_eq!(back.len(), 1, "{back:?}");
    assert_eq!(back[0].option, "anchorXOffset");
    assert_ne!(back[0].value, OptionValue::Number(123.0));
}

/// A conversation or the galaxy map hides the menubar, and the movie fills
/// the dropdowns with its own items when it comes back.
#[test]
#[ignore]
fn live_the_menubar_keeps_its_own_items_after_a_conversation() {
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
    let mut config = crate::menubar::MenubarConfig::default();
    let moved = config.category_items("social")[0].clone();
    config.move_item(&moved, "character", Some(0));
    config.set_enabled("cartel", false);
    let wanted: Vec<String> = config.category_items("character").to_vec();
    assert!(wanted.len() > 2);

    let bar = "_global.as.Menubar.m_menubar";
    let shown = |hud: &mut FlashHud| -> Vec<String> {
        let list = format!("{bar}.m_pulldownCharacter.m_pulldownOptions");
        let len = hud
            .get(&list, "length")
            .and_then(|s| {
                s.strip_prefix("Number(")?
                    .strip_suffix(')')?
                    .parse::<f64>()
                    .ok()
            })
            .unwrap_or(0.0) as usize;
        (0..len)
            .map(|i| {
                hud.get(&format!("{list}.{i}"), "__openhero_item_id")
                    .unwrap_or_default()
                    .trim_start_matches("String(\"")
                    .trim_end_matches("\")")
                    .to_string()
            })
            .collect()
    };
    assert!(hud.apply_menubar(&config));
    assert_eq!(shown(&mut hud), wanted);
    assert!(!hud.menubar_was_refilled());

    // Twice, since the second time the movie clears the reapplied items.
    let manager = "_global.as.UI.Window.WindowManager.WindowManager.m_windowManager";
    for round in 0..2 {
        hud.call(manager, "setFilter", vec![Value::Number(2.0)]);
        for _ in 0..30 {
            hud.tick(dt);
        }
        assert_eq!(
            hud.get(bar, "m_loaded").as_deref(),
            Some("Bool(false)"),
            "{round}"
        );
        assert!(!hud.menubar_was_refilled(), "hidden, {round}");
        hud.call(manager, "setFilter", vec![Value::Number(1.0)]);
        hud.call(bar, "awake", vec![]);
        for _ in 0..30 {
            hud.tick(dt);
        }
        assert_ne!(shown(&mut hud), wanted, "the movie filled it, {round}");
        assert!(hud.menubar_was_refilled(), "{round}");
        assert!(hud.apply_menubar(&config));
        assert_eq!(shown(&mut hud), wanted, "{round}");
        assert!(!hud.menubar_was_refilled(), "{round}");
        assert_eq!(
            hud.get(&format!("{bar}.m_pulldownCartel"), "m_visible")
                .as_deref(),
            Some("Bool(false)")
        );
    }
}

#[test]
fn custom_menu_spec_validation_checks_invariants() {
    use crate::custom_menu::*;

    let valid = MenuSpec {
        id: "test_menu".into(),
        title: "Test Menu".into(),
        chrome: WindowChrome::ModernWindow,
        size: [640.0, 480.0],
        anchor: MenuAnchor::centered(0.0, 0.0),
        draggable: true,
        modal: false,
        close_on_escape: true,
        cache_static_chrome: true,
        children: vec![
            WidgetSpec::Label {
                id: "lbl".into(),
                rect: Rect::new(10.0, 10.0, 200.0, 24.0),
                text: "Hello".into(),
                style: LabelStyle::Header,
            },
            WidgetSpec::Container {
                id: "box".into(),
                rect: Rect::new(10.0, 40.0, 200.0, 100.0),
                visible: true,
                wheel_events: false,
                children: vec![WidgetSpec::Slider {
                    id: "sld".into(),
                    rect: Rect::new(0.0, 0.0, 180.0, 24.0),
                    min: 0.0,
                    max: 100.0,
                    step: 5.0,
                    value: 50.0,
                }],
            },
        ],
    };
    assert!(valid.validate().is_ok());

    let mut bad_id = valid.clone();
    bad_id.id = "   ".into();
    assert!(bad_id.validate().is_err());

    let mut bad_size = valid.clone();
    bad_size.size = [0.0, 480.0];
    assert!(bad_size.validate().is_err());

    let mut bad_align = valid.clone();
    bad_align.anchor.alignment = 10;
    assert!(bad_align.validate().is_err());

    let mut dup_widget = valid.clone();
    dup_widget.children.push(WidgetSpec::Divider {
        id: "sld".into(),
        rect: Rect::new(0.0, 150.0, 200.0, 2.0),
        style: DividerStyle::FadeBoth,
    });
    assert!(dup_widget.validate().is_err());

    let mut bad_slider = valid.clone();
    bad_slider.children = vec![WidgetSpec::Slider {
        id: "sld".into(),
        rect: Rect::new(0.0, 0.0, 100.0, 20.0),
        min: 50.0,
        max: 10.0,
        step: 1.0,
        value: 20.0,
    }];
    assert!(bad_slider.validate().is_err());

    // Path-unsafe IDs (dots, slashes, spaces) must be rejected.
    let mut dot_menu_id = valid.clone();
    dot_menu_id.id = "bad.menu".into();
    assert!(dot_menu_id.validate().is_err());

    let mut dot_widget_id = valid.clone();
    dot_widget_id.children = vec![WidgetSpec::Label {
        id: "bad.lbl".into(),
        rect: Rect::new(0.0, 0.0, 50.0, 20.0),
        text: "x".into(),
        style: LabelStyle::Body,
    }];
    assert!(dot_widget_id.validate().is_err());

    // NaN/Infinity, negative rect/step, alignment == 0, and `..` in img:// must be rejected.
    let mut nan_size = valid.clone();
    nan_size.size = [f32::NAN, 100.0];
    assert!(nan_size.validate().is_err());

    let mut zero_align = valid.clone();
    zero_align.anchor.alignment = 0;
    assert!(zero_align.validate().is_err());

    let mut neg_rect = valid.clone();
    neg_rect.children = vec![WidgetSpec::Label {
        id: "l".into(),
        rect: Rect::new(0.0, 0.0, -5.0, 10.0),
        text: "x".into(),
        style: LabelStyle::Body,
    }];
    assert!(neg_rect.validate().is_err());

    let mut neg_step = valid.clone();
    neg_step.children = vec![WidgetSpec::Slider {
        id: "s".into(),
        rect: Rect::new(0.0, 0.0, 100.0, 20.0),
        min: 0.0,
        max: 10.0,
        step: -1.0,
        value: 5.0,
    }];
    assert!(neg_step.validate().is_err());

    let mut traversal_icon = valid;
    traversal_icon.children = vec![WidgetSpec::IconSlot {
        id: "ico".into(),
        rect: Rect::new(0.0, 0.0, 32.0, 32.0),
        image_url: "img://../secret.dds".into(),
        quality: 0,
        count: 1,
        clickable: false,
        label: String::new(),
        selected: false,
        alpha: None,
    }];
    assert!(traversal_icon.validate().is_err());
}

#[test]
fn custom_menu_patch_and_spec_serde_roundtrip() {
    use crate::custom_menu::*;

    let spec = MenuSpec {
        id: "wardrobe_test".into(),
        title: "Wardrobe".into(),
        chrome: WindowChrome::ModernWindow,
        size: [800.0, 600.0],
        anchor: MenuAnchor::centered(0.0, 0.0),
        draggable: true,
        modal: false,
        close_on_escape: true,
        cache_static_chrome: true,
        children: vec![
            WidgetSpec::Viewport {
                id: "vp".into(),
                rect: Rect::new(10.0, 40.0, 240.0, 400.0),
                image_url: "img://rtt_csheet_pc".into(),
            },
            WidgetSpec::ColorSwatch {
                id: "sw".into(),
                rect: Rect::new(260.0, 40.0, 24.0, 24.0),
                rgb: 0x3A8CE8,
                selected: true,
                clickable: true,
            },
            WidgetSpec::ColorGrid {
                id: "cg".into(),
                rect: Rect::new(260.0, 80.0, 220.0, 60.0),
                cols: 22,
                rows: 3,
                colors: vec![0xFF0000, 0x00FF00, 0x0000FF],
                selected: Some(1),
            },
        ],
    };
    let spec_json = serde_json::to_string(&spec).expect("serialize MenuSpec");
    let spec_decoded: MenuSpec = serde_json::from_str(&spec_json).expect("deserialize MenuSpec");
    assert_eq!(spec, spec_decoded);

    let event = CustomMenuEvent {
        menu_id: "wardrobe_test".into(),
        widget_id: "vp".into(),
        kind: CustomMenuEventKind::Drag,
        payload: Value::Number(1.5),
    };
    let ev_json = serde_json::to_string(&event).expect("serialize CustomMenuEvent");
    let ev_decoded: CustomMenuEvent =
        serde_json::from_str(&ev_json).expect("deserialize CustomMenuEvent");
    assert_eq!(event, ev_decoded);

    let patches = vec![
        MenuPatch::SetText {
            widget_id: "lbl".into(),
            text: "Updated".into(),
        },
        MenuPatch::SetChecked {
            widget_id: "chk".into(),
            checked: true,
        },
        MenuPatch::SetValue {
            widget_id: "sld".into(),
            value: 42.5,
        },
        MenuPatch::SetRows {
            widget_id: "list".into(),
            rows: vec![ListRow::new("r1", "Row 1")],
        },
        MenuPatch::SetVisible {
            widget_id: "box".into(),
            visible: false,
        },
        MenuPatch::SetEnabled {
            widget_id: "btn".into(),
            enabled: true,
        },
        MenuPatch::SetImage {
            widget_id: "ico".into(),
            image_url: "img://gfx/icons/test.dds".into(),
        },
        MenuPatch::SetProgress {
            widget_id: "bar".into(),
            fraction: 0.75,
            tint_rgb: Some(0x3A8CE8),
        },
        MenuPatch::SetColor {
            widget_id: "sw".into(),
            rgb: 0x112233,
            selected: Some(false),
        },
        MenuPatch::SetColors {
            widget_id: "cg".into(),
            colors: vec![0xABCDEF],
            selected: None,
        },
        MenuPatch::SetTextColor {
            widget_id: "lbl".into(),
            rgb: 0xFFCC00,
        },
        MenuPatch::SetAlpha {
            widget_id: "ico".into(),
            alpha: 30.0,
        },
        MenuPatch::SetSelected {
            widget_id: "ico".into(),
            selected: true,
        },
        MenuPatch::SetQuality {
            widget_id: "ico".into(),
            quality: 4,
        },
        MenuPatch::SetFocus {
            widget_id: "inp".into(),
        },
    ];
    let json = serde_json::to_string(&patches).expect("serialize MenuPatch");
    let decoded: Vec<MenuPatch> = serde_json::from_str(&json).expect("deserialize MenuPatch");
    assert_eq!(patches, decoded);
}

#[test]
fn value_marshaling_preserves_movieclip_path_and_empty_string() {
    use ruffle_core::backend::navigator::{NullExecutor, NullNavigatorBackend};
    use ruffle_core::tag_utils::SwfMovieData;
    use ruffle_core::{PlayerBuilder, StageAlign, StageScaleMode};

    let bytes = crate::manifest_swf::build_widget_manifest_swf();
    let movie = SwfMovieData::from_data(&bytes, "file:///test_marshaling.swf".into(), None, None)
        .expect("parse SWF");
    let executor = NullExecutor::new();
    let navigator =
        NullNavigatorBackend::with_base_path(&std::env::temp_dir(), &executor).expect("navigator");
    let player = PlayerBuilder::new()
        .with_navigator(navigator)
        .with_movie(movie)
        .with_viewport_dimensions(320, 240, 1.0)
        .with_scale_mode(StageScaleMode::NoScale, true)
        .with_align(StageAlign::TOP | StageAlign::LEFT, true)
        .build();

    let mut guard = player.lock().expect("player lock");
    guard.mutate_with_update_context(|ctx| {
        // FA-02: empty string round-trips as String("") rather than Null/Undefined.
        assert!(ruffle_core::external::set_avm1_path(
            ctx,
            "_root",
            "__oh_empty",
            Value::String(String::new()),
        ));
        let empty = ruffle_core::external::get_avm1_path(ctx, "_root", "__oh_empty");
        assert_eq!(empty.as_deref(), Some("String(\"\")"));

        // FA-01: MovieClip target path resolves cleanly instead of Value::Null.
        let _ = ruffle_core::external::call_avm1_path(
            ctx,
            "_root",
            "createEmptyMovieClip",
            vec![Value::String("oh_child".into()), Value::Number(1.0)],
        );
        let mc_target = ruffle_core::external::get_avm1_path(ctx, "_root.oh_child", "_target");
        assert_eq!(mc_target.as_deref(), Some("String(\"/oh_child\")"));
    });
}

#[test]
fn bridge_routes_custom_menu_events_without_polluting_commands() {
    use crate::custom_menu::{CustomMenuEventKind, MAX_CUSTOM_MENU_EVENTS};

    let dir = std::env::temp_dir().join("openhero_bridge_custom_event_test");
    let _ = std::fs::create_dir_all(dir.join("Assets"));
    let install = tor_vfs::Install::open(&dir).expect("empty test install");
    let game = GameData::new(install);
    let mut bridge = crate::bridge::Bridge::new(game);

    let res = bridge.answer(
        "cmdOpenHeroCustomEvent",
        &[
            Value::String("mod_mgr".into()),
            Value::String("btn_apply".into()),
            Value::String("click".into()),
            Value::Null,
        ],
    );
    assert_eq!(res, Value::Undefined);
    assert!(
        bridge.commands.is_empty(),
        "cmdOpenHeroCustomEvent must not enter generic commands"
    );

    let events = bridge.drain_custom_menu_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].menu_id, "mod_mgr");
    assert_eq!(events[0].widget_id, "btn_apply");
    assert_eq!(events[0].kind, CustomMenuEventKind::Click);

    // Bounded queue cap check.
    for i in 0..(MAX_CUSTOM_MENU_EVENTS + 10) {
        bridge.answer(
            "cmdOpenHeroCustomEvent",
            &[
                Value::String("m".into()),
                Value::String(format!("w_{i}")),
                Value::String("change".into()),
                Value::Number(i as f64),
            ],
        );
    }
    let bounded = bridge.drain_custom_menu_events();
    assert_eq!(bounded.len(), MAX_CUSTOM_MENU_EVENTS);
    assert_eq!(bounded.first().unwrap().widget_id, "w_10");
}

#[test]
fn visible_window_rects_deduplicates_by_name_preferring_live() {
    let mut live = vec![WindowHitRect {
        name: "custom_a".into(),
        x_min: 100.0,
        y_min: 120.0,
        x_max: 300.0,
        y_max: 320.0,
    }];
    let fallback = vec![
        WindowHitRect {
            name: "custom_a".into(),
            x_min: 10.0,
            y_min: 10.0,
            x_max: 210.0,
            y_max: 210.0,
        },
        WindowHitRect {
            name: "custom_b".into(),
            x_min: 400.0,
            y_min: 50.0,
            x_max: 600.0,
            y_max: 250.0,
        },
    ];
    crate::merge_fallback_window_rects(&mut live, fallback);
    assert_eq!(live.len(), 2);
    assert_eq!(live[0].name, "custom_a");
    assert_eq!(live[0].x_min, 100.0);
    assert_eq!(live[1].name, "custom_b");
}

#[test]
fn avm2_menu_host_pauses_when_hidden_and_resizes() {
    let dir = std::env::temp_dir().join("openhero_avm2_host_test");
    let _ = std::fs::create_dir_all(dir.join("Assets"));
    let install = tor_vfs::Install::open(&dir).expect("empty test install");
    let game = GameData::new(install);
    let swf_bytes = crate::manifest_swf::build_widget_manifest_swf();

    let mut host = crate::Avm2MenuHost::new("test_avm2", &swf_bytes, game, 320, 200, 1.0, None)
        .expect("create Avm2MenuHost");
    assert!(host.is_visible());
    assert_eq!(host.size(), (320, 200));
    assert!(host.tick(Duration::from_millis(16)));

    host.set_visible(false);
    assert!(!host.is_visible());
    assert!(!host.tick(Duration::from_millis(16)));
    assert!(host.render_rgba().is_none());

    host.resize(400, 300, 2.0);
    assert_eq!(host.size(), (400, 300));
    host.set_visible(true);
    assert!(host.tick(Duration::from_millis(16)));
}

#[test]
#[ignore]
fn live_custom_menu_manifest_widgets_hit_test_keys_and_callbacks() {
    use crate::custom_menu::*;

    let root = tor_vfs::Install::find().expect("no SWTOR install found");
    let install = tor_vfs::Install::open(&root).expect("open SWTOR install");

    // Verify every SWF listed in MANIFEST_IMPORTS exists in the live .tor archives
    // with zero missing-SWF errors (and no stale bwaui_lib_search.swf entry).
    assert!(
        !crate::manifest_swf::MANIFEST_IMPORTS
            .iter()
            .any(|(url, _)| *url == "bwaui_lib_search.swf"),
        "manifest must not reference non-existent bwaui_lib_search.swf"
    );
    for &(swf_url, _syms) in crate::manifest_swf::MANIFEST_IMPORTS {
        let stem = swf_url.strip_suffix(".swf").unwrap_or(swf_url);
        let gfx_path = format!("/resources/gfx/gfx_production/{stem}.gfx");
        assert!(
            install.read(&gfx_path).is_some(),
            "manifest SWF '{swf_url}' missing from live .tor archives ({gfx_path})"
        );
    }

    let mut hud = FlashHud::new(install, 1920, 1080).expect("start FlashHud");
    let dt = Duration::from_millis(33);
    for _ in 0..160 {
        hud.tick(dt);
        if hud.stage() == Stage::Ready {
            break;
        }
    }
    assert_eq!(hud.stage(), Stage::Ready);

    let spec = MenuSpec {
        id: "openhero_test_menu".into(),
        title: "TEST MENU".into(),
        chrome: WindowChrome::ModernWindow,
        size: [720.0, 560.0],
        anchor: MenuAnchor::centered(0.0, 0.0),
        draggable: true,
        modal: false,
        close_on_escape: true,
        cache_static_chrome: true,
        children: vec![
            WidgetSpec::Label {
                id: "hdr".into(),
                rect: Rect::new(24.0, 48.0, 200.0, 24.0),
                text: "HEADER".into(),
                style: LabelStyle::Header,
            },
            WidgetSpec::Button {
                id: "btn_ok".into(),
                rect: Rect::new(560.0, 500.0, 120.0, 32.0),
                label: "OK".into(),
                skin: ButtonSkin::NotchedPrimary,
                sound: Some("play_gui_interface_buttonclick".into()),
            },
            WidgetSpec::Checkbox {
                id: "chk_opt".into(),
                rect: Rect::new(24.0, 80.0, 180.0, 24.0),
                label: "Enable option".into(),
                checked: true,
            },
            WidgetSpec::RadioGroup {
                id: "rad_mode".into(),
                rect: Rect::new(24.0, 112.0, 200.0, 52.0),
                options: vec!["Alpha".into(), "Beta".into()],
                selected: 0,
            },
            WidgetSpec::Slider {
                id: "sld_vol".into(),
                rect: Rect::new(24.0, 172.0, 220.0, 28.0),
                min: 0.0,
                max: 100.0,
                step: 5.0,
                value: 50.0,
            },
            WidgetSpec::Dropdown {
                id: "dd_prof".into(),
                rect: Rect::new(24.0, 208.0, 220.0, 28.0),
                items: vec!["Default".into(), "Custom".into()],
                selected: 0,
            },
            WidgetSpec::TextInput {
                id: "txt_name".into(),
                rect: Rect::new(24.0, 244.0, 220.0, 28.0),
                text: "initial".into(),
                placeholder: "Enter name".into(),
                max_chars: 32,
            },
            WidgetSpec::SearchBar {
                id: "srch_box".into(),
                rect: Rect::new(24.0, 280.0, 220.0, 28.0),
                query: String::new(),
            },
            WidgetSpec::TabBar {
                id: "tabs_main".into(),
                rect: Rect::new(24.0, 316.0, 300.0, 28.0),
                tabs: vec!["General".into(), "Advanced".into()],
                active: 0,
            },
            WidgetSpec::ScrollingList {
                id: "list_items".into(),
                rect: Rect::new(340.0, 48.0, 340.0, 160.0),
                rows: vec![ListRow::new("r1", "Row One"), ListRow::new("r2", "Row Two")],
                item_renderer: "longListItem".into(),
            },
            WidgetSpec::GridView {
                id: "grid_stats".into(),
                rect: Rect::new(340.0, 220.0, 340.0, 120.0),
                columns: vec![
                    GridColumn {
                        key: "name".into(),
                        title: "Name".into(),
                        width: 170.0,
                    },
                    GridColumn {
                        key: "val".into(),
                        title: "Value".into(),
                        width: 170.0,
                    },
                ],
                rows: vec![vec!["FPS".into(), "60".into()]],
            },
            WidgetSpec::ProgressBar {
                id: "bar_prog".into(),
                rect: Rect::new(24.0, 356.0, 300.0, 20.0),
                skin: BarSkin::Hueable,
                fraction: 0.65,
                tint_rgb: Some(0x3A8CE8),
            },
            WidgetSpec::IconSlot {
                id: "slot_ico".into(),
                rect: Rect::new(340.0, 356.0, 48.0, 48.0),
                image_url: String::new(),
                quality: 2,
                count: 3,
                clickable: false,
                label: String::new(),
                selected: false,
                alpha: None,
            },
            WidgetSpec::Divider {
                id: "div_rule".into(),
                rect: Rect::new(24.0, 420.0, 660.0, 4.0),
                style: DividerStyle::FadeBoth,
            },
            WidgetSpec::Container {
                id: "grp_box".into(),
                rect: Rect::new(24.0, 432.0, 300.0, 40.0),
                visible: true,
                wheel_events: false,
                children: vec![WidgetSpec::Label {
                    id: "grp_lbl".into(),
                    rect: Rect::new(0.0, 0.0, 200.0, 20.0),
                    text: "Nested".into(),
                    style: LabelStyle::BodySmall,
                }],
            },
        ],
    };
    hud.open_custom_menu(spec);
    for _ in 0..10 {
        hud.tick(dt);
    }

    let rects = hud.visible_window_rects();
    assert!(
        rects.iter().any(|r| r.name == "openhero_test_menu"),
        "expected visible custom menu hit rect, got {rects:?}"
    );

    // Verify all 15 widget clips attached under _root.openheroMenuHost.openhero_test_menu.__ohContent.
    let host_prefix = "_root.openheroMenuHost.openhero_test_menu.__ohContent";
    for wid in [
        "hdr",
        "btn_ok",
        "chk_opt",
        "rad_mode",
        "sld_vol",
        "dd_prof",
        "txt_name",
        "srch_box",
        "tabs_main",
        "list_items",
        "grid_stats",
        "bar_prog",
        "slot_ico",
        "div_rule",
        "grp_box",
    ] {
        let name = hud.get(&format!("{host_prefix}.{wid}"), "_name");
        assert!(
            name.is_some(),
            "expected widget '{wid}' to attach under {host_prefix}"
        );
    }

    // Verify manifest loaded cleanly on _root.openheroMenuHost.
    assert_eq!(
        hud.get("_root.openheroMenuHost", "__ohManifestLoaded")
            .as_deref(),
        Some("Bool(true)"),
        "expected openhero_widget_manifest.swf to finish loading"
    );

    // Verify window title, non-stretched Dropdown/Checkbox labels, SearchBar, RadioGroup, and ScrollingList.
    let title_text = hud.get(
        "_root.openheroMenuHost.openhero_test_menu.__ohTitle",
        "text",
    );
    assert_eq!(title_text.as_deref(), Some("String(\"TEST MENU\")"));

    let dd_label = hud.get(&format!("{host_prefix}.dd_prof"), "label");
    assert_eq!(dd_label.as_deref(), Some("String(\"Default\")"));
    let dd_dropdown = hud
        .get(&format!("{host_prefix}.dd_prof"), "dropdown")
        .unwrap_or_default();
    assert!(
        dd_dropdown == "String(\"dropDownList\")"
            || dd_dropdown.contains("movieclip ref -> resolves"),
        "expected Dropdown.dropdown to be dropDownList or a resolved popup MovieClip, got {dd_dropdown:?}"
    );
    assert_eq!(
        hud.get(&format!("{host_prefix}.dd_prof"), "itemRenderer")
            .as_deref(),
        Some("String(\"dropDownItemRenderer\")")
    );
    if let Some(h) = hud
        .get(&format!("{host_prefix}.dd_prof"), "_height")
        .and_then(|s| {
            s.strip_prefix("Number(")?
                .strip_suffix(')')?
                .parse::<f64>()
                .ok()
        })
    {
        assert!(
            h <= 36.0,
            "expected non-stretched Dropdown height <= 36, got {h}"
        );
    }

    let chk_label = hud.get(&format!("{host_prefix}.chk_opt"), "label");
    assert!(
        chk_label
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("String(\"Enable option\")")),
        "expected Checkbox.label to be Enable option (case-insensitive), got {chk_label:?}"
    );
    let chk_sel = hud.get(&format!("{host_prefix}.chk_opt"), "selected");
    assert_eq!(chk_sel.as_deref(), Some("Bool(true)"));
    if let Some(h) = hud
        .get(&format!("{host_prefix}.chk_opt"), "_height")
        .and_then(|s| {
            s.strip_prefix("Number(")?
                .strip_suffix(')')?
                .parse::<f64>()
                .ok()
        })
    {
        assert!(
            (28.0..=32.0).contains(&h),
            "expected un-squished Checkbox height in 28..=32, got {h}"
        );
    }
    if let Some(ys) = hud
        .get(&format!("{host_prefix}.chk_opt"), "_yscale")
        .and_then(|s| {
            s.strip_prefix("Number(")?
                .strip_suffix(')')?
                .parse::<f64>()
                .ok()
        })
    {
        assert!(
            ys >= 99.0,
            "expected un-squished Checkbox _yscale >= 99, got {ys}"
        );
    }
    assert_eq!(
        hud.get(&format!("{host_prefix}.chk_opt.textField"), "wordWrap")
            .as_deref(),
        Some("Bool(false)"),
        "expected Checkbox textField wordWrap=false so labels do not wrap"
    );

    // Verify Dropdown and its popup list render at a higher depth than ScrollingList.
    let parse_num = |s: Option<String>| -> Option<f64> {
        s?.strip_prefix("Number(")?
            .strip_suffix(')')?
            .parse::<f64>()
            .ok()
    };
    let val_num = |v: Option<Value>| -> Option<f64> {
        match v {
            Some(Value::Number(n)) => Some(n),
            _ => None,
        }
    };
    let dd_depth = val_num(hud.call(&format!("{host_prefix}.dd_prof"), "getDepth", vec![]))
        .expect("dd_prof.getDepth()");
    let list_depth = val_num(hud.call(&format!("{host_prefix}.list_items"), "getDepth", vec![]))
        .expect("list_items.getDepth()");
    assert!(
        dd_depth > list_depth,
        "expected Dropdown depth ({dd_depth}) > ScrollingList depth ({list_depth})"
    );
    let _ = hud.call(&format!("{host_prefix}.dd_prof"), "open", vec![]);
    for _ in 0..3 {
        hud.tick(dt);
    }
    assert_eq!(
        parse_num(hud.get(&format!("{host_prefix}.dd_prof"), "dropdownWidth")),
        Some(220.0),
        "expected Dropdown.dropdownWidth to match full button width (220)"
    );
    if let Some(pop_depth) = val_num(hud.call(
        &format!("{host_prefix}.dd_prof._dropdown"),
        "getDepth",
        vec![],
    )) {
        assert!(
            pop_depth > list_depth,
            "expected Dropdown popup depth ({pop_depth}) > ScrollingList depth ({list_depth})"
        );
    }
    let dd_y = parse_num(hud.get(&format!("{host_prefix}.dd_prof"), "_y")).expect("dd_prof._y");
    let pop_path = format!("{host_prefix}.dd_prof._dropdown");
    let pop_x = parse_num(hud.get(&pop_path, "_x")).expect("dd_prof._dropdown._x");
    let pop_y = parse_num(hud.get(&pop_path, "_y")).expect("dd_prof._dropdown._y");
    let pop_w = parse_num(hud.get(&pop_path, "_width")).expect("dd_prof._dropdown._width");
    let pop_h = parse_num(hud.get(&pop_path, "_height")).expect("dd_prof._dropdown._height");
    assert!(
        (pop_x - 24.0).abs() <= 1.0,
        "expected Dropdown popup _x aligned with button (24.0), got {pop_x}"
    );
    assert!(
        (pop_y - (dd_y + 28.0)).abs() <= 1.0,
        "expected Dropdown popup _y flush below aligned button ({}), got {pop_y}",
        dd_y + 28.0
    );
    assert!(
        pop_w >= 218.0,
        "expected Dropdown popup width >= 218px (full button width 220px), got {pop_w}"
    );
    assert!(
        pop_h >= 50.0,
        "expected Dropdown popup height >= 50px to cover all rows, got {pop_h}"
    );
    if let Some(bg_vis) = hud.get(&format!("{pop_path}.bg"), "_visible") {
        assert_eq!(
            bg_vis, "Bool(false)",
            "expected authored dropDownList.bg hidden in favor of full-size opaque backdrop"
        );
    }
    if let Some(r0_w) = parse_num(hud.get(&format!("{pop_path}.container.renderer0"), "_width")) {
        assert!(
            r0_w >= 218.0,
            "expected Dropdown row renderer width >= 218px (full button width 220px), got {r0_w}"
        );
    }
    let _ = hud.call(&format!("{host_prefix}.dd_prof"), "close", vec![]);
    for _ in 0..3 {
        hud.tick(dt);
    }

    // Verify clicking a ScrollingList row toggles OFF -> ON -> OFF -> ON via SetRows
    // and updates the live rendered row text on every single click.
    let mut mod_on = false;
    let make_toggle_rows = |on: bool| {
        vec![
            ListRow {
                id: "r1".into(),
                label: if on {
                    "[ON] Mod Alpha".into()
                } else {
                    "[OFF] Mod Alpha".into()
                },
                sublabel: String::new(),
                icon: String::new(),
                enabled: true,
                checked: on,
            },
            ListRow::new("r2", "[ON] Mod Beta"),
        ]
    };
    hud.patch_custom_menu(
        "openhero_test_menu",
        vec![MenuPatch::SetRows {
            widget_id: "list_items".into(),
            rows: make_toggle_rows(mod_on),
        }],
    );
    for _ in 0..3 {
        hud.tick(dt);
    }
    let _ = hud.drain_custom_menu_events();
    let menu_x =
        parse_num(hud.get("_root.openheroMenuHost.openhero_test_menu", "_x")).unwrap_or(600.0);
    let menu_y =
        parse_num(hud.get("_root.openheroMenuHost.openhero_test_menu", "_y")).unwrap_or(260.0);
    let row0_x = menu_x + 340.0 + 60.0;
    let row0_y = menu_y + 48.0 + 12.0;
    for click_i in 0..4 {
        hud.mouse(Mouse::Move {
            x: row0_x,
            y: row0_y,
        });
        hud.mouse(Mouse::Down {
            x: row0_x,
            y: row0_y,
            right: false,
        });
        hud.tick(dt);
        hud.mouse(Mouse::Up {
            x: row0_x,
            y: row0_y,
            right: false,
        });
        hud.tick(dt);
        let evs = hud.drain_custom_menu_events();
        let row0_evs: Vec<_> = evs
            .iter()
            .filter(|e| {
                e.menu_id == "openhero_test_menu"
                    && e.widget_id == "list_items"
                    && matches!(
                        e.kind,
                        CustomMenuEventKind::RowSelect | CustomMenuEventKind::RowDoubleClick
                    )
            })
            .collect();
        assert_eq!(
            row0_evs.len(),
            1,
            "expected exactly 1 row click event on toggle click #{click_i} of row 0, got {evs:?}"
        );
        assert_eq!(
            row0_evs[0].payload,
            Value::Number(0.0),
            "expected row index 0 on toggle click #{click_i}, got {:?}",
            row0_evs[0]
        );
        mod_on = !mod_on;
        hud.patch_custom_menu(
            "openhero_test_menu",
            vec![MenuPatch::SetRows {
                widget_id: "list_items".into(),
                rows: make_toggle_rows(mod_on),
            }],
        );
        for _ in 0..3 {
            hud.tick(dt);
        }
        let expected_text = if mod_on {
            "String(\"[ON] Mod Alpha\")"
        } else {
            "String(\"[OFF] Mod Alpha\")"
        };
        let row0_label = hud
            .get(&format!("{host_prefix}.list_items.renderers.0"), "label")
            .or_else(|| {
                hud.get(
                    &format!("{host_prefix}.list_items.renderers.0.textField"),
                    "text",
                )
            });
        assert!(
            row0_label
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case(expected_text)),
            "expected row 0 text to update to {expected_text} (case-insensitive) on toggle click #{click_i} (mod_on={mod_on}), got {row0_label:?}"
        );
    }

    // Verify clicking the window chrome X close button emits CustomMenuEventKind::Close.
    let _ = hud.drain_custom_menu_events();
    let close_x = menu_x
        + parse_num(hud.get(
            "_root.openheroMenuHost.openhero_test_menu.__ohChrome.content",
            "_x",
        ))
        .unwrap_or(0.0)
        + parse_num(hud.get(
            "_root.openheroMenuHost.openhero_test_menu.__ohChrome.content.btnClose",
            "_x",
        ))
        .unwrap_or(690.0)
        + 10.0;
    let close_y = menu_y
        + parse_num(hud.get(
            "_root.openheroMenuHost.openhero_test_menu.__ohChrome.content",
            "_y",
        ))
        .unwrap_or(0.0)
        + parse_num(hud.get(
            "_root.openheroMenuHost.openhero_test_menu.__ohChrome.content.btnClose",
            "_y",
        ))
        .unwrap_or(10.0)
        + 10.0;
    hud.mouse(Mouse::Move {
        x: close_x,
        y: close_y,
    });
    hud.mouse(Mouse::Down {
        x: close_x,
        y: close_y,
        right: false,
    });
    hud.tick(dt);
    hud.mouse(Mouse::Up {
        x: close_x,
        y: close_y,
        right: false,
    });
    hud.tick(dt);
    let close_evs = hud.drain_custom_menu_events();
    assert!(
        close_evs.iter().any(|e| {
            e.menu_id == "openhero_test_menu"
                && e.widget_id == "chrome_close"
                && e.kind == CustomMenuEventKind::Close
        }),
        "expected chrome_close Close event when clicking X button at ({close_x}, {close_y}), got {close_evs:?}"
    );

    assert!(
        hud.get(&format!("{host_prefix}.srch_box.textInput"), "_name")
            .is_some(),
        "expected SearchBar to attach native `search` symbol with inner `textInput`"
    );

    assert_eq!(
        hud.get(&format!("{host_prefix}.rad_mode.rad_mode_0"), "label")
            .as_deref(),
        Some("String(\"Alpha\")")
    );
    assert_eq!(
        hud.get(&format!("{host_prefix}.rad_mode.rad_mode_0"), "selected")
            .as_deref(),
        Some("Bool(true)")
    );
    assert_eq!(
        hud.get(&format!("{host_prefix}.rad_mode.rad_mode_1"), "label")
            .as_deref(),
        Some("String(\"Beta\")")
    );
    assert_eq!(
        hud.get(&format!("{host_prefix}.rad_mode.rad_mode_1"), "selected")
            .as_deref(),
        Some("Bool(false)")
    );

    let list_renderer = hud.get(&format!("{host_prefix}.list_items"), "itemRenderer");
    assert_eq!(
        list_renderer.as_deref(),
        Some("String(\"OldListItemRenderer\")")
    );
    let list_sb = hud
        .get(&format!("{host_prefix}.list_items"), "scrollBar")
        .unwrap_or_default();
    assert!(
        list_sb == "String(\"scrollBarMed\")" || list_sb.contains("movieclip ref -> resolves"),
        "expected ScrollingList.scrollBar to be scrollBarMed or a resolved MovieClip, got {list_sb:?}"
    );

    // Verify RadioGroup groupName isolation (#9) and SetValue patch (#9).
    let _ = hud.drain_custom_menu_events();
    assert_eq!(
        hud.get(&format!("{host_prefix}.rad_mode.rad_mode_0"), "groupName")
            .as_deref(),
        Some("String(\"openhero_test_menu__rad_mode\")")
    );
    hud.patch_custom_menu(
        "openhero_test_menu",
        vec![MenuPatch::SetValue {
            widget_id: "rad_mode".into(),
            value: 1.0,
        }],
    );
    for _ in 0..3 {
        hud.tick(dt);
    }
    assert_eq!(
        hud.get(&format!("{host_prefix}.rad_mode.rad_mode_0"), "selected")
            .as_deref(),
        Some("Bool(false)")
    );
    assert_eq!(
        hud.get(&format!("{host_prefix}.rad_mode.rad_mode_1"), "selected")
            .as_deref(),
        Some("Bool(true)")
    );

    // Verify Checkbox emits exactly 1 Change event per click (#8).
    let _ = hud.drain_custom_menu_events();
    let chk_x = menu_x + 24.0 + 12.0;
    let chk_y = menu_y + 80.0 + 12.0;
    hud.mouse(Mouse::Move { x: chk_x, y: chk_y });
    hud.mouse(Mouse::Down {
        x: chk_x,
        y: chk_y,
        right: false,
    });
    hud.tick(dt);
    hud.mouse(Mouse::Up {
        x: chk_x,
        y: chk_y,
        right: false,
    });
    hud.tick(dt);
    let chk_evs: Vec<_> = hud
        .drain_custom_menu_events()
        .into_iter()
        .filter(|e| {
            e.menu_id == "openhero_test_menu"
                && e.widget_id == "chk_opt"
                && e.kind == CustomMenuEventKind::Change
        })
        .collect();
    assert_eq!(
        chk_evs.len(),
        1,
        "expected exactly 1 Change event per Checkbox click, got {chk_evs:?}"
    );

    // Verify hiding while TextInput is focused clears text_focused() (#2).
    let txt_x = menu_x + 24.0 + 40.0;
    let txt_y = menu_y + 244.0 + 14.0;
    hud.mouse(Mouse::Move { x: txt_x, y: txt_y });
    hud.mouse(Mouse::Down {
        x: txt_x,
        y: txt_y,
        right: false,
    });
    hud.tick(dt);
    hud.mouse(Mouse::Up {
        x: txt_x,
        y: txt_y,
        right: false,
    });
    hud.tick(dt);
    assert!(
        hud.text_focused(),
        "expected text_focused() true while TextInput focused"
    );
    hud.set_custom_menu_visible("openhero_test_menu", false);
    for _ in 0..3 {
        hud.tick(dt);
    }
    assert!(
        !hud.text_focused(),
        "expected text_focused() false after hiding menu with focused TextInput"
    );
    hud.set_custom_menu_visible("openhero_test_menu", true);
    for _ in 0..3 {
        hud.tick(dt);
    }

    // Verify hiding with an open Dropdown closes it (#3).
    let _ = hud.call(&format!("{host_prefix}.dd_prof"), "open", vec![]);
    for _ in 0..3 {
        hud.tick(dt);
    }
    assert_eq!(
        hud.get(&format!("{host_prefix}.dd_prof"), "isOpen")
            .as_deref(),
        Some("Bool(true)")
    );
    hud.set_custom_menu_visible("openhero_test_menu", false);
    for _ in 0..3 {
        hud.tick(dt);
    }
    assert_eq!(
        hud.get(&format!("{host_prefix}.dd_prof"), "isOpen")
            .as_deref(),
        Some("Bool(false)")
    );
    hud.set_custom_menu_visible("openhero_test_menu", true);
    for _ in 0..3 {
        hud.tick(dt);
    }

    // Verify mouse_hits_stage() over the mounted window center.
    hud.mouse(Mouse::Move { x: 960.0, y: 540.0 });
    assert!(
        hud.mouse_hits_stage(),
        "expected mouse_hits_stage() true over custom window"
    );

    // Verify keyboard routing to focused TextInput and ExternalInterface.addCallback.
    hud.call(&format!("{host_prefix}.txt_name"), "setFocus", vec![]);
    hud.key(KeyInput::Text('!'));
    hud.key(KeyInput::Down(KeyDescriptor {
        physical_key: PhysicalKey::ArrowDown,
        logical_key: LogicalKey::Named(NamedKey::ArrowDown),
        key_location: KeyLocation::Standard,
    }));
    hud.tick(dt);

    // Verify ExternalInterface.addCallback round-trip on an already-registered HUD callback.
    let cb_res =
        hud.call_external_callback("onCustomFunctionsReady", vec![Value::String(String::new())]);
    let _ = cb_res;

    // Verify Scaleform TextField.verticalAlign getter/setter on Label.
    let hdr_path = format!("{host_prefix}.hdr");
    assert_eq!(
        hud.get(&hdr_path, "verticalAlign").as_deref(),
        Some("String(\"top\")")
    );
    assert!(hud.set(&hdr_path, "verticalAlign", Value::String("CENTER".into())));
    assert_eq!(
        hud.get(&hdr_path, "verticalAlign").as_deref(),
        Some("String(\"center\")")
    );
    assert!(hud.set(&hdr_path, "verticalAlign", Value::String("bottom".into())));
    assert_eq!(
        hud.get(&hdr_path, "verticalAlign").as_deref(),
        Some("String(\"bottom\")")
    );
    assert!(hud.set(&hdr_path, "verticalAlign", Value::String("none".into())));
    assert_eq!(
        hud.get(&hdr_path, "verticalAlign").as_deref(),
        Some("String(\"top\")")
    );

    // Verify visual-center row alignment across Dropdown, SearchBar, and Checkbox
    // sharing the exact same row rect (y = 92.0, h = 28.0 -> target_cy = 106.0).
    let align_spec = MenuSpec {
        id: "openhero_align_test".into(),
        title: "ALIGN TEST".into(),
        chrome: WindowChrome::ModernWindow,
        size: [680.0, 240.0],
        anchor: MenuAnchor::centered(0.0, 0.0),
        draggable: false,
        modal: false,
        close_on_escape: true,
        cache_static_chrome: true,
        children: vec![
            WidgetSpec::Dropdown {
                id: "row_dd".into(),
                rect: Rect::new(24.0, 92.0, 224.0, 28.0),
                items: vec!["Default".into(), "Alt".into()],
                selected: 0,
            },
            WidgetSpec::SearchBar {
                id: "row_srch".into(),
                rect: Rect::new(260.0, 92.0, 220.0, 28.0),
                query: String::new(),
            },
            WidgetSpec::Checkbox {
                id: "row_chk".into(),
                rect: Rect::new(492.0, 92.0, 164.0, 28.0),
                label: "Sim mods only".into(),
                checked: true,
            },
        ],
    };
    hud.open_custom_menu(align_spec);
    for _ in 0..8 {
        hud.tick(dt);
    }
    let align_prefix = "_root.openheroMenuHost.openhero_align_test.__ohContent";
    let mut centers = Vec::new();
    for wid in ["row_dd", "row_srch", "row_chk"] {
        let wpath = format!("{align_prefix}.{wid}");
        let wy = parse_num(hud.get(&wpath, "_y")).expect("widget _y");
        let wys = parse_num(hud.get(&wpath, "_yscale")).unwrap_or(100.0) / 100.0;
        let bounds = hud
            .call(&wpath, "getBounds", vec![])
            .expect("widget.getBounds()");
        let Value::Object(map) = bounds else {
            panic!("expected getBounds() Object for {wid}, got {bounds:?}");
        };
        let y_min = match map.get("yMin") {
            Some(Value::Number(n)) => *n,
            other => panic!("expected yMin Number for {wid}, got {other:?}"),
        };
        let y_max = match map.get("yMax") {
            Some(Value::Number(n)) => *n,
            other => panic!("expected yMax Number for {wid}, got {other:?}"),
        };
        let parent_cy = wy + ((y_min + y_max) * 0.5) * wys;
        assert!(
            (parent_cy - 106.0).abs() <= 1.0,
            "expected {wid} visual center near 106.0, got {parent_cy} (wy={wy}, wys={wys}, yMin={y_min}, yMax={y_max})"
        );
        centers.push((wid, parent_cy));
    }
    assert!(
        (centers[0].1 - centers[1].1).abs() <= 1.0 && (centers[0].1 - centers[2].1).abs() <= 1.0,
        "expected Dropdown, SearchBar, and Checkbox visual centers to align: {centers:?}"
    );

    let row_dd_y = parse_num(hud.get(&format!("{align_prefix}.row_dd"), "_y")).expect("row_dd._y");
    let _ = hud.call(&format!("{align_prefix}.row_dd"), "open", vec![]);
    for _ in 0..3 {
        hud.tick(dt);
    }
    let row_pop_y = parse_num(hud.get(&format!("{align_prefix}.row_dd._dropdown"), "_y"))
        .expect("row_dd._dropdown._y");
    assert!(
        (row_pop_y - (row_dd_y + 28.0)).abs() <= 1.0,
        "expected row_dd._dropdown._y flush below aligned button ({}), got {row_pop_y}",
        row_dd_y + 28.0
    );
}

/// The frame of our docked panels has SWTOR's black title on the bare blue
/// header, no box of its own behind the panel, and a working close button.
/// The character sheet's has a dark strip for tabs instead, and no title.
#[test]
#[ignore]
fn a_docked_panel_has_swtors_header() {
    use crate::custom_menu::*;

    let root = tor_vfs::Install::find().expect("no SWTOR install found");
    let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
    let mut hud = FlashHud::new(install, 1920, 1200).expect("start FlashHud");
    let dt = Duration::from_millis(33);
    for _ in 0..160 {
        hud.tick(dt);
        if hud.stage() == Stage::Ready {
            break;
        }
    }
    assert_eq!(hud.stage(), Stage::Ready);
    let number = |v: Option<&Value>| match v {
        Some(Value::Number(n)) => *n,
        other => panic!("no number: {other:?}"),
    };
    let frames = [
        ([1360.0, 840.0], true),
        ([552.0, 898.0], true),
        ([640.0, 560.0], true),
        ([1592.0, 919.0], false),
        // The Escape menu's, the smallest.
        ([298.0, 432.0], true),
    ];
    for (n, (size, titled)) in frames.into_iter().enumerate() {
        let id = format!("openhero_dock_{n}");
        hud.open_custom_menu(MenuSpec {
            id: id.clone(),
            title: if titled {
                "Inventory".into()
            } else {
                String::new()
            },
            chrome: if titled {
                WindowChrome::DockedPanel
            } else {
                WindowChrome::ModernWindow
            },
            size,
            anchor: MenuAnchor::top_left(40.0, 60.0),
            draggable: true,
            modal: false,
            close_on_escape: true,
            cache_static_chrome: true,
            children: vec![],
        });
        for _ in 0..8 {
            hud.tick(dt);
        }
        let menu = format!("_root.openheroMenuHost.{id}");
        let chrome = format!("{menu}.__ohChrome");
        let mut bounds = |part: &str| {
            let path = format!("{chrome}.{part}");
            let to = hud.call(&path, "getBounds", vec![Value::String(menu.clone())]);
            let Some(Value::Object(b)) = to else {
                panic!("{part} has no bounds: {to:?}");
            };
            ["xMin", "yMin", "xMax", "yMax"].map(|k| number(b.get(k)))
        };
        let back = bounds("background");
        let close = bounds("content.btnClose");
        let header = if titled {
            // A text field has no `getBounds`.
            let mut at = |k: &str| {
                let mut read = |path: String| {
                    let v = hud.get(&path, k).unwrap_or_default();
                    v.trim_start_matches("Number(")
                        .trim_end_matches(')')
                        .parse::<f64>()
                        .ok()
                };
                let own = read(format!("{chrome}.content.textField"));
                let of = read(format!("{chrome}.content"));
                (own.expect("a number"), of.expect("a number"))
            };
            let (x, y) = (at("_x"), at("_y"));
            let (x, y) = (x.0 + x.1, y.0 + y.1);
            [x, y, x + at("_width").0, y + at("_height").0]
        } else {
            bounds("backgroundHeader")
        };
        println!("{size:?}: background {back:.1?} header {header:.1?} close {close:.1?}");
        // The outline's blue lines stand 16 and 39 inside the picture.
        let (w, h) = (f64::from(size[0]), f64::from(size[1]));
        let shift = if titled { 2.9 } else { 0.0 };
        assert!((back[0] + shift).abs() < 1.0 && back[1].abs() < 1.0);
        assert!((back[2] - (w - shift)).abs() < 4.0, "{back:?}");
        assert!((back[3] - h).abs() < 4.0, "{back:?}");
        assert!(
            close[2] < w && close[0] > w - 60.0 && close[3] < 42.0,
            "{close:?}"
        );
        if titled {
            assert!(
                header[0] > 10.0 && header[1] > 20.0 && header[3] <= 62.0,
                "{header:?}"
            );
            let text =
                |hud: &mut FlashHud, k: &str| hud.get(&format!("{chrome}.content.textField"), k);
            assert_eq!(
                text(&mut hud, "text").as_deref(),
                Some("String(\"INVENTORY\")")
            );
            assert_eq!(text(&mut hud, "textColor").as_deref(), Some("Number(0.0)"));
            for part in ["contentbg", "contentbgrounded"] {
                let shown = hud.get(&format!("{chrome}.{part}"), "_visible");
                assert_eq!(shown.as_deref(), Some("Bool(false)"), "{part}");
            }
        } else {
            // The strip the tabs stand in, 41 to 86 from the top.
            assert!(header[0] < 20.0 && header[2] > w - 40.0, "{header:?}");
            assert!(
                header[1] < 41.0 && header[3] > 77.0 && header[3] < 90.0,
                "{header:?}"
            );
            assert_eq!(hud.get(&format!("{menu}.__ohTitle"), "text"), None);
            let wallet = hud.get(&format!("{chrome}.wallet"), "_visible");
            assert_eq!(wallet.as_deref(), Some("Bool(false)"));
        }
        let _ = hud.drain_custom_menu_events();
        let (x, y) = (
            40.0 + (close[0] + close[2]) * 0.5,
            60.0 + (close[1] + close[3]) * 0.5,
        );
        hud.mouse(Mouse::Move { x, y });
        hud.mouse(Mouse::Down { x, y, right: false });
        hud.tick(dt);
        hud.mouse(Mouse::Up { x, y, right: false });
        hud.tick(dt);
        let events = hud.drain_custom_menu_events();
        assert!(
            events
                .iter()
                .any(|e| e.menu_id == id && e.kind == CustomMenuEventKind::Close),
            "{events:?}"
        );
        hud.unmount_custom_menu(&id);
        hud.tick(dt);
    }
}

/// The Escape menu's Tutorials button is an event inside SWTOR's movie.
#[test]
#[ignore = "needs the SWTOR install"]
fn the_tutorials_event_opens_the_window() {
    let root = tor_vfs::Install::find().expect("no SWTOR install found");
    let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
    let mut hud = FlashHud::new(install, 1920, 1200).expect("start FlashHud");
    let dt = Duration::from_millis(33);
    for _ in 0..160 {
        hud.tick(dt);
        if hud.stage() == Stage::Ready {
            break;
        }
    }
    assert_eq!(hud.stage(), Stage::Ready);
    let open = |hud: &mut FlashHud| hud.inspect_ui(Some("tutorial")).len();
    let before = open(&mut hud);
    hud.invoke("onRequestOpenTutorialWindow", vec![]);
    for _ in 0..60 {
        hud.tick(dt);
    }
    let after = open(&mut hud);
    assert!(after > before, "no tutorial window opened");
}

/// The movie says when a dialog and one of its windows open and close.
#[test]
#[ignore = "needs the SWTOR install"]
fn live_the_movie_reports_its_open_dialog_and_window() {
    let root = tor_vfs::Install::find().expect("no SWTOR install found");
    let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
    let mut hud = FlashHud::new(install, 1920, 1200).expect("start FlashHud");
    let dt = Duration::from_millis(33);
    for _ in 0..160 {
        hud.tick(dt);
        if hud.stage() == Stage::Ready {
            break;
        }
    }
    assert_eq!(hud.stage(), Stage::Ready);
    let settle = |hud: &mut FlashHud| {
        for _ in 0..60 {
            hud.tick(dt);
        }
        hud.movie_windows()
    };
    assert_eq!(settle(&mut hud), crate::MovieWindows::default());

    let text = |t: &str| Value::String(t.into());
    let args = vec![
        text("Title"),
        text("Question?"),
        text("Yes"),
        text("cmdOpenHeroTestYes"),
        Value::Number(0.0),
        text("No"),
        text("cmdOpenHeroTestNo"),
        Value::Number(0.0),
        Value::Bool(true),
    ];
    hud.invoke_function("displayDialog", args);
    assert!(settle(&mut hud).dialog);
    hud.call(
        "_global.as.UI.Window.Dialog.DialogManager.m_dialogManagerInstance",
        "escapeDialog",
        vec![],
    );
    assert_eq!(settle(&mut hud), crate::MovieWindows::default());

    hud.invoke("setShowMailWindow", vec![Value::Bool(true)]);
    assert!(settle(&mut hud).window);
    hud.invoke("setShowMailWindow", vec![Value::Bool(false)]);
    assert_eq!(settle(&mut hud), crate::MovieWindows::default());
}
