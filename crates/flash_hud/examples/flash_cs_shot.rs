//! Run SWTOR's character select (`bwaui_character_select`) from the install
//! with no window, give it a few characters and save one frame, listing the
//! calls it made on the game.
//!
//! usage: flash_cs_shot <out.png> [width] [height] [seconds]

use std::time::Duration;

use flash_hud::{CHARACTER_SELECT_ROOT, FlashHud, Value};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let out = args
        .get(1)
        .ok_or("usage: flash_cs_shot <out.png> [width] [height] [seconds]")?;
    let width: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1920);
    let height: u32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1080);
    let seconds: f32 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(6.0);

    let root = tor_vfs::Install::find().ok_or("no SWTOR install found")?;
    let install = tor_vfs::Install::open(&root).map_err(|e| e.to_string())?;
    // `CS_ROOT=<movie>`: another front-end root, such as the creator's
    // `bwaui_character_create`.
    let root_name: &'static str = match std::env::var("CS_ROOT") {
        Ok(name) => Box::leak(name.into_boxed_str()),
        Err(_) => CHARACTER_SELECT_ROOT,
    };
    let mut hud = FlashHud::new_root(install, width, height, None, root_name)?;

    flash_hud::set_front_end(flash_hud::FrontEnd {
        legacy: "Thronefulx".into(),
        characters: 2,
        max_characters: 50,
        stories: [
            "jediknight",
            "jediconsular",
            "trooper",
            "smuggler",
            "sithwarrior",
            "sithsorcerer",
            "spy",
            "bountyhunter",
        ]
        .iter()
        .enumerate()
        .map(|(i, icon)| (icon.to_string(), [i == 0, false, false]))
        .collect(),
    });
    let n = |v: f64| Value::Number(v);
    let s = |v: &str| Value::String(v.into());
    let b = Value::Bool;
    // name, id, isRepublic, planet, class icon, level, "Level n Class",
    // refundable, boosted, nameChange, originShard, active, character type,
    // preferred difficulty, pending, season character, origin's name
    let toon =
        |name: &str, id: f64, rep: bool, planet: &str, icon: &str, level: f64, line: &str| {
            vec![
                s(name),
                n(id),
                b(rep),
                s(planet),
                s(icon),
                n(level),
                s(line),
                b(false),
                b(false),
                b(false),
                s(""),
                b(true),
                n(1.0),
                n(1.0),
                b(false),
                b(false),
                s("Jedi Knight"),
            ]
        };
    let mut list = Vec::new();
    // `CS_MORE=N`: that many more characters, to scroll through.
    let more: u32 = std::env::var("CS_MORE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    list.extend(toon(
        "Thronefulx",
        1.0,
        true,
        "Tython",
        "larger/guardian",
        2.0,
        "Level 2 Jedi Knight",
    ));
    list.extend(toon(
        "Vekra",
        2.0,
        false,
        "Hutta",
        "larger/mercenary",
        10.0,
        "Level 10 Bounty Hunter",
    ));
    for i in 0..more {
        list.extend(toon(
            &format!("Extra {i}"),
            f64::from(i + 3),
            i % 2 == 0,
            "Taris",
            "larger/smuggler",
            f64::from(i + 20),
            &format!("Level {} Gunslinger", i + 20),
        ));
    }
    hud.invoke("createCharacterButtons", list);
    hud.invoke("onCharacterBoostCount", vec![n(0.0)]);
    hud.invoke(
        "setSelectedCharacter",
        vec![n(std::env::var("CS_SELECT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1.0))],
    );

    let step = Duration::from_secs_f32(1.0 / 60.0);
    for frame in 0..(seconds * 60.0) as u32 {
        hud.tick(step);
        if frame % 60 == 0 {
            eprintln!("{:5.2}s {:?}", frame as f32 / 60.0, hud.stage());
        }
    }
    // The server's name goes to the loader's `_global.setShardName`, and the
    // banner and title fill once the game says its strings are loaded.
    let shard = hud.call(
        "_global",
        "setShardName",
        vec![Value::String("OpenHero".into())],
    );
    eprintln!("setShardName -> {shard:?}");
    hud.invoke("guiLocaleStringTableLoaded", vec![]);
    for _ in 0..30 {
        hud.tick(step);
    }
    // `CS_DRAG=x0,y0,x1,y1`: held down and moved over thirty frames,
    // logging the calls the movie makes.
    if let Ok(drag) = std::env::var("CS_DRAG") {
        let v: Vec<f64> = drag.split(',').filter_map(|v| v.parse().ok()).collect();
        if v.len() == 4 {
            hud.mouse(flash_hud::Mouse::Move { x: v[0], y: v[1] });
            hud.tick(step);
            hud.mouse(flash_hud::Mouse::Down {
                x: v[0],
                y: v[1],
                right: false,
            });
            for i in 1..=30 {
                let t = f64::from(i) / 30.0;
                hud.mouse(flash_hud::Mouse::Move {
                    x: v[0] + (v[2] - v[0]) * t,
                    y: v[1] + (v[3] - v[1]) * t,
                });
                hud.tick(step);
            }
            hud.mouse(flash_hud::Mouse::Up {
                x: v[2],
                y: v[3],
                right: false,
            });
            for _ in 0..30 {
                hud.tick(step);
            }
        }
    }
    // `CS_CLICK=x,y;x,y`: clicks, each followed by two seconds, logging the
    // calls the movie makes.
    if let Ok(clicks) = std::env::var("CS_CLICK") {
        for p in clicks.split(';') {
            let p: Vec<f64> = p.split(',').filter_map(|v| v.parse().ok()).collect();
            if p.len() != 2 {
                continue;
            }
            eprintln!("click {},{}", p[0], p[1]);
            hud.mouse(flash_hud::Mouse::Move { x: p[0], y: p[1] });
            hud.tick(step);
            hud.mouse(flash_hud::Mouse::Down {
                x: p[0],
                y: p[1],
                right: false,
            });
            hud.tick(step);
            hud.mouse(flash_hud::Mouse::Up {
                x: p[0],
                y: p[1],
                right: false,
            });
            for _ in 0..120 {
                hud.tick(step);
                for (name, args) in hud.take_commands() {
                    eprintln!("  command {name} {args:?}");
                }
            }
        }
    }
    // `CS_TYPE=<text>`: typed into the focused field.
    if let Ok(text) = std::env::var("CS_TYPE") {
        for c in text.chars() {
            hud.type_text(flash_hud::Typing::Char(c));
            hud.tick(step);
        }
        for _ in 0..30 {
            hud.tick(step);
        }
    }
    // `CS_UI=<filter>`: the elements on screen whose path holds it.
    if let Ok(filter) = std::env::var("CS_UI") {
        for e in hud.inspect_ui(Some(&filter)) {
            eprintln!(
                "ui: {} [{}] {:.0},{:.0} {:.0}x{:.0} {:?}",
                e.path, e.kind, e.x, e.y, e.width, e.height, e.text
            );
        }
    }
    // The selected row's layout, as the movie measures it.
    let slot = "_global.as.CharacterSelect.SelectionPanel.m_selectionPanelInstance.m_currentSlot";
    let status = format!("{slot}.m_statusWindow");
    let play = format!("{status}.m_btnTxtStatus");
    eprintln!(
        "status window getWidth -> {:?}",
        hud.call(&status, "getWidth", vec![])
    );
    eprintln!(
        "play button getWidth -> {:?}",
        hud.call(&play, "getWidth", vec![])
    );
    eprintln!(
        "play button getBackgroundWidth -> {:?}",
        hud.call(&play, "getBackgroundWidth", vec![])
    );
    for name in ["_x", "_width", "_xscale"] {
        eprintln!(
            "endcap {name} = {:?}",
            hud.get(&format!("{slot}.m_endcap"), name)
        );
    }
    eprintln!(
        "status clip _width = {:?}",
        hud.get(&format!("{status}.m_movieClip"), "_width")
    );
    let text = format!("{play}.m_buttonTextbox");
    for m in ["getWidth", "getTextWidth", "getXPosition"] {
        eprintln!("play text {m} -> {:?}", hud.call(&text, m, vec![]));
    }
    for v in [
        "m_textLeftSpacing",
        "m_textRightSpacing",
        "m_textMinWidth",
        "m_dynamic_window_scale_x",
        "m_isDynamicWidth",
        "m_width",
        "m_buttonText",
    ] {
        eprintln!("play {v} = {:?}", hud.get(&play, v));
    }
    for v in [
        "htmlText",
        "_width",
        "textWidth",
        "autoSize",
        "text",
        "_xscale",
    ] {
        eprintln!(
            "play textfield {v} = {:?}",
            hud.get(&format!("{text}.m_textField"), v)
        );
    }
    for m in ["getTextFormat", "getNewTextFormat"] {
        if let Some(Value::Object(f)) = hud.call(&format!("{text}.m_textField"), m, vec![]) {
            let pick: Vec<_> = f
                .iter()
                .filter(|(k, _)| {
                    matches!(
                        k.as_str(),
                        "size" | "font" | "letterSpacing" | "bold" | "kerning"
                    )
                })
                .collect();
            eprintln!("play textfield {m} -> {pick:?}");
        }
    }
    for c in ["ENDCAP_DEFAULT_X", "ENDCAP_DEFAULT_WIDTH", "BTN_OFFSET"] {
        eprintln!(
            "slot const {c} = {:?}",
            hud.get("_global.as.CharacterSelect.CharacterSlot", c)
        );
    }
    eprintln!(
        "button x = {:?}",
        hud.call(&format!("{slot}.m_btnCharacter"), "getXPosition", vec![])
    );
    for (name, count) in hud.calls() {
        eprintln!("call {name} x{count}");
    }
    for (name, args) in hud.take_commands() {
        eprintln!("command {name} {args:?}");
    }
    for (obj, v) in [
        ("m_btnCharacter.m_movieClip", "_alpha"),
        ("m_btnCharacter", "m_isDisabled"),
        ("m_btnCharacter", "m_isSelected"),
        ("m_btnCharacter.m_nameTextbox.m_textField", "_alpha"),
        ("m_btnCharacter.m_nameTextbox.m_textField", "htmlText"),
        ("m_btnCharacter.m_classIconMC", "_alpha"),
        ("m_movieClip", "_alpha"),
    ] {
        eprintln!(
            "selected {obj}.{v} = {:?}",
            hud.get(&format!("{slot}.{obj}"), v)
        );
    }
    let panel = "_global.as.CharacterSelect.SelectionPanel.m_selectionPanelInstance";
    for i in 0..2 {
        let name = format!("{panel}.m_charSlots.{i}.m_btnCharacter.m_nameTextbox.m_textField");
        if let Some(Value::Object(f)) = hud.call(&name, "getTextFormat", vec![]) {
            let pick: Vec<_> = f
                .iter()
                .filter(|(k, _)| matches!(k.as_str(), "color" | "font" | "size" | "bold"))
                .collect();
            eprintln!(
                "slot {i} name format {pick:?} selected {:?} style {:?}",
                hud.get(
                    &format!("{panel}.m_charSlots.{i}.m_btnCharacter"),
                    "m_isSelected"
                ),
                hud.get(
                    &format!("{panel}.m_charSlots.{i}.m_btnCharacter.m_nameTextbox"),
                    "m_currentStyle"
                )
            );
        }
        for target in [
            "m_btnCharacter.m_nameTextbox.m_textField",
            "m_btnCharacter.m_nameTextbox.m_movieClip",
            "m_btnCharacter.m_movieClip",
            "m_btnCharacter.m_classIconMC",
        ] {
            eprintln!(
                "slot {i} {target} filters {:?} blend {:?}",
                hud.get(&format!("{panel}.m_charSlots.{i}.{target}"), "filters"),
                hud.get(&format!("{panel}.m_charSlots.{i}.{target}"), "blendMode")
            );
        }
        for target in [
            "m_btnCharacter.m_nameTextbox.m_movieClip",
            "m_btnCharacter.m_movieClip",
            "m_btnCharacter.m_classIconMC",
            "m_movieClip",
        ] {
            let ct = format!("{panel}.m_charSlots.{i}.{target}.transform.colorTransform");
            eprintln!(
                "slot {i} {target} colour r{:?} g{:?} b{:?} a{:?} +r{:?}",
                hud.get(&ct, "redMultiplier"),
                hud.get(&ct, "greenMultiplier"),
                hud.get(&ct, "blueMultiplier"),
                hud.get(&ct, "alphaMultiplier"),
                hud.get(&ct, "redOffset")
            );
        }
        for target in [
            "m_btnCharacter.m_nameTextbox.m_textField",
            "m_btnCharacter.m_nameTextbox.m_movieClip",
            "m_btnCharacter.m_movieClip",
            "m_btnCharacter.m_classIconMC",
            "m_movieClip",
        ] {
            let f = format!("{panel}.m_charSlots.{i}.{target}.filters");
            let n = hud.get(&f, "length");
            let first = format!("{f}.0");
            eprintln!(
                "slot {i} {target} filters n={n:?} first: color {:?} alpha {:?} blurX {:?} strength {:?} inner {:?} knockout {:?} distance {:?}",
                hud.get(&first, "color"),
                hud.get(&first, "alpha"),
                hud.get(&first, "blurX"),
                hud.get(&first, "strength"),
                hud.get(&first, "inner"),
                hud.get(&first, "knockout"),
                hud.get(&first, "distance")
            );
        }
        let tf = format!("{panel}.m_charSlots.{i}.m_btnCharacter.m_nameTextbox.m_textField");
        eprintln!(
            "slot {i} name textColor {:?} htmlText {:?} html {:?}",
            hud.get(&tf, "textColor"),
            hud.get(&tf, "htmlText"),
            hud.get(&tf, "html")
        );
        if let Some(Value::Object(f)) = hud.call(
            &tf,
            "getTextFormat",
            vec![Value::Number(0.0), Value::Number(1.0)],
        ) {
            eprintln!("slot {i} name first char colour {:?}", f.get("color"));
        }
        let icon = format!("{panel}.m_charSlots.{i}.m_btnCharacter.m_classIconMC");
        eprintln!("slot {i} icon transform {:?}", hud.get(&icon, "_alpha"));
    }
    // `CS_AT=x,y,w,h`: every visible element that overlaps that box (HUD
    // pixels), to find what is drawn over a spot.
    if let Ok(at) = std::env::var("CS_AT") {
        let b: Vec<f64> = at.split(',').filter_map(|v| v.parse().ok()).collect();
        if b.len() == 4 {
            for e in hud.inspect_ui(None) {
                let overlaps = e.x < b[0] + b[2]
                    && e.x + e.width > b[0]
                    && e.y < b[1] + b[3]
                    && e.y + e.height > b[1];
                if overlaps {
                    eprintln!(
                        "over: {} [{}] {:.0},{:.0} {:.0}x{:.0} {:?}",
                        e.path, e.kind, e.x, e.y, e.width, e.height, e.text
                    );
                }
            }
        }
    }
    // `CS_POINT=x,y`: every object drawn at that pixel, in order.
    if let Ok(at) = std::env::var("CS_POINT") {
        let p: Vec<f64> = at.split(',').filter_map(|v| v.parse().ok()).collect();
        if p.len() == 2 {
            for line in hud.objects_at(p[0], p[1]) {
                eprintln!("at: {line}");
            }
        }
    }
    for clip in [
        "m_buttonMC",
        "m_buttonMC.instance114",
        "m_buttonMC.instance114.instance126",
        "m_buttonMC.instance114.instance115",
    ] {
        let p = format!("{slot}.m_btnCharacter.m_movieClip.{clip}");
        eprintln!(
            "state {clip}: cacheAsBitmap {:?} blendMode {:?} _alpha {:?} filters {:?} frame {:?}",
            hud.get(&p, "cacheAsBitmap"),
            hud.get(&p, "blendMode"),
            hud.get(&p, "_alpha"),
            hud.get(&format!("{p}.filters"), "length"),
            hud.get(&p, "_currentframe")
        );
    }
    // `CS_RETEXT=1`: set the selected name's text again, to see whether its
    // drawn colour is stale.
    if std::env::var_os("CS_RETEXT").is_some() {
        let tf = format!("{slot}.m_btnCharacter.m_nameTextbox.m_textField");
        let text = hud.get(&tf, "text");
        eprintln!(
            "retext {text:?}: {}",
            hud.set(&tf, "text", Value::String("Vekra".into()))
        );
        for _ in 0..3 {
            hud.tick(step);
        }
    }
    // `CS_HIDE=<member>,...`: hide parts of the selected row, to see which
    // one covers what.
    if let Ok(hide) = std::env::var("CS_HIDE") {
        for member in hide.split(',') {
            let path = match member.strip_prefix("panel:") {
                Some(rest) => format!(
                    "_global.as.CharacterSelect.SelectionPanel.m_selectionPanelInstance.{rest}"
                ),
                None => format!("{slot}.{member}"),
            };
            let ok = hud.set(&path, "_visible", Value::Bool(false))
                || hud
                    .call(&path, "setVisible", vec![Value::Bool(false)])
                    .is_some();
            eprintln!("hide {member}: {ok}");
        }
        for _ in 0..3 {
            hud.tick(step);
        }
    }
    let (w, h, rgba) = hud.render().ok_or("no frame")?;
    image::save_buffer(out, &rgba, w, h, image::ColorType::Rgba8).map_err(|e| e.to_string())?;
    eprintln!("saved {out}");
    Ok(())
}
