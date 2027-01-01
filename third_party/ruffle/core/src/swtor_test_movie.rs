//! A movie with SWTOR's classes and names on a screen of 1280 by 800, for the
//! tests of what the host does with SWTOR's own interface. It is written here,
//! so no file is needed.

use crate::PlayerBuilder;
use crate::external::install_readable_windows;
use crate::limits::ExecutionLimit;
use crate::player::Player;
use crate::tag_utils::SwfMovieData;
use std::sync::{Arc, Mutex};
use swf::avm1::types::{Action, DefineFunction, Value as Pushed};
use swf::{Header, Rectangle, SwfStr, Tag, Twips};

pub(crate) type Code = Vec<Action<'static>>;

pub(crate) fn push(value: Pushed<'_>) -> Code {
    let mut out = Vec::new();
    swf::avm1::write::Writer::new(&mut out)
        .write_push(&[value])
        .unwrap();
    vec![
        swf::avm1::read::Reader::new(out.leak())
            .read_action()
            .unwrap(),
    ]
}

pub(crate) fn text(s: &str) -> Code {
    push(Pushed::Str(SwfStr::from_utf8_str(s)))
}

pub(crate) fn real(n: f64) -> Code {
    push(Pushed::Double(n))
}

pub(crate) fn bytes(code: &[Action<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut writer = swf::avm1::write::Writer::new(&mut out);
    for action in code {
        writer.write_action(action).unwrap();
    }
    out
}

/// `a.b.c`.
pub(crate) fn at(path: &str) -> Code {
    let mut parts = path.split('.');
    let mut code = text(parts.next().unwrap());
    code.push(Action::GetVariable);
    for part in parts {
        code.extend(text(part));
        code.push(Action::GetMember);
    }
    code
}

pub(crate) fn set(object: &str, name: &str, value: Code) -> Code {
    [at(object), text(name), value, vec![Action::SetMember]].concat()
}

/// `object.method(args)` with its answer on the stack.
pub(crate) fn ask(object: &str, method: &str, args: &[Code]) -> Code {
    let mut code: Code = args.iter().rev().flatten().cloned().collect();
    code.extend(push(Pushed::Int(args.len() as i32)));
    code.extend(at(object));
    code.extend(text(method));
    code.push(Action::CallMethod);
    code
}

pub(crate) fn call(object: &str, method: &str, args: &[Code]) -> Code {
    [ask(object, method, args), vec![Action::Pop]].concat()
}

pub(crate) fn function(params: &[&str], body: &[Code]) -> Code {
    let names = params
        .iter()
        .map(|p| SwfStr::from_utf8_str(p.to_string().leak()))
        .collect();
    vec![Action::DefineFunction(DefineFunction {
        name: SwfStr::from_utf8_str(""),
        params: names,
        actions: bytes(&body.concat()).leak(),
    })]
}

pub(crate) fn object() -> Code {
    [
        push(Pushed::Int(0)),
        text("Object"),
        vec![Action::NewObject],
    ]
    .concat()
}

/// Fills the upper left corner of a clip.
pub(crate) fn area(clip: &str, w: f64, h: f64) -> Code {
    [
        call(clip, "beginFill", &[real(255.0), real(100.0)]),
        call(clip, "moveTo", &[real(0.0), real(0.0)]),
        call(clip, "lineTo", &[real(w), real(0.0)]),
        call(clip, "lineTo", &[real(w), real(h)]),
        call(clip, "lineTo", &[real(0.0), real(h)]),
        call(clip, "endFill", &[]),
    ]
    .concat()
}

/// A window of SWTOR's: a clip with a frame, `window`, that has the close
/// button. A unit of it takes two thirds of a pixel at a window scale of 1.
pub(crate) fn window(
    name: &str,
    depth: f64,
    (width, height): (f64, f64),
    (x, y): (f64, f64),
) -> Code {
    let frame = format!("{name}.window");
    let close = format!("{frame}.btnClose");
    let scaled = |by: &str| {
        let unit = [real(200.0 / 3.0), at("scale"), vec![Action::Multiply]].concat();
        set("this", by, unit)
    };
    let side = |length: f64, by: &str| {
        let pixels = [
            real(length / 100.0),
            at(by),
            vec![Action::Multiply, Action::Return],
        ];
        function(&[], &pixels)
    };
    [
        call("_root", "createEmptyMovieClip", &[text(name), real(depth)]),
        call(name, "createEmptyMovieClip", &[text("window"), real(1.0)]),
        area(&frame, width, height),
        call(
            &frame,
            "createEmptyMovieClip",
            &[text("btnClose"), real(1.0)],
        ),
        area(&close, 30.0, 30.0),
        set(&close, "_x", real(width - 45.0)),
        set(&close, "_y", real(6.0)),
        set(name, "_x", real(x)),
        set(name, "_y", real(y)),
        set(name, "m_windowScale", real(1.0)),
        set(
            name,
            "setWindowScale",
            function(
                &["scale"],
                &[
                    set("this", "m_windowScale", at("scale")),
                    scaled("_xscale"),
                    scaled("_yscale"),
                ],
            ),
        ),
        set(
            name,
            "setAnchorOffset",
            function(
                &["x", "y"],
                &[set("this", "_x", at("x")), set("this", "_y", at("y"))],
            ),
        ),
        set(name, "getWidth", side(width, "this._xscale")),
        set(name, "getHeight", side(height, "this._yscale")),
        call(name, "setWindowScale", &[real(1.0)]),
    ]
    .concat()
}

/// Three windows of which only the mission log is open, as large as SWTOR draws
/// it on a Steam Deck. The script `more` runs at the end of the movie's own.
pub(crate) fn deck_with(more: Code) -> Arc<Mutex<Player>> {
    deck_of(Vec::new(), more)
}

/// The same, with these tags at the start of the movie.
pub(crate) fn deck_of(tags: Vec<Tag<'_>>, more: Code) -> Arc<Mutex<Player>> {
    let mut script = set("_global", "as", object());
    for path in [
        "as.Loader",
        "as.Loader.MainHudLoader",
        "as.Loader.MainHudLoader.m_mainHudInstance",
        "as.Loader.MainHudLoader.m_mainHudInstance._newWindows",
        "as.UI",
        "as.UI.Window",
        "as.UI.Window.LayoutManager",
        "as.UI.Window.LayoutManager.LayoutManager",
        "as.UI.Window.LayoutManager.LayoutManager.m_layoutManager",
        "as.UI.Window.LayoutManager.LayoutManager.m_layoutManager.m_movableWindowLayouts",
        "as.UI.Window.WindowManager",
        "as.UI.Window.WindowManager.WindowManager",
        "as.UI.Window.WindowManager.manager",
    ] {
        let (inside, name) = path.rsplit_once('.').unwrap();
        script.extend(set(inside, name, object()));
    }
    let managers = "as.UI.Window.WindowManager";
    let one = format!("{managers}.manager");
    let edge = format!("{managers}.WindowManagerEdgeAnchor");
    script.extend(set(managers, "WindowManagerEdgeAnchor", function(&[], &[])));
    script.extend(set(
        &format!("{edge}.prototype"),
        "scaleWindow",
        function(
            &["w"],
            &[call("w", "setWindowScale", &[at("w.m_windowScale")])],
        ),
    ));
    let new_edge = [
        push(Pushed::Int(0)),
        at(managers),
        text("WindowManagerEdgeAnchor"),
        vec![Action::NewMethod],
    ];
    script.extend(set(&one, "edge", new_edge.concat()));
    script.extend(set(
        &one,
        "layoutWindow",
        function(&["w"], &[call("this.edge", "scaleWindow", &[at("w")])]),
    ));
    script.extend(set(
        &format!("{managers}.WindowManager"),
        "getWindowManager",
        function(&[], &[at(&one), vec![Action::Return]]),
    ));

    script.extend(window("log", 10.0, (1387.0, 985.0), (100.0, 60.0)));
    script.extend(window("ship", 20.0, (600.0, 500.0), (40.0, 40.0)));
    script.extend(window("options", 30.0, (900.0, 700.0), (0.0, 0.0)));
    script.extend(set("ship", "_visible", real(0.0)));
    script.extend(set("options", "_visible", real(0.0)));
    script.extend(set("log", "_ohWindowKey", text("LogWindow")));
    script.extend(set(
        "as.Loader.MainHudLoader.m_mainHudInstance._newWindows",
        "LogWindow",
        at("log"),
    ));
    let layouts = "as.UI.Window.LayoutManager.LayoutManager.m_layoutManager.m_movableWindowLayouts";
    for (key, window) in [
        ("LogLayout", "log"),
        ("ShipWindow", "ship"),
        ("PreferencesWindow", "options"),
    ] {
        script.extend(set(layouts, key, object()));
        script.extend(set(&format!("{layouts}.{key}"), "m_window", at(window)));
    }

    script.extend(more);

    let mut root = Vec::new();
    let script = bytes(&script);
    let header = Header {
        stage_size: Rectangle {
            x_min: Twips::ZERO,
            x_max: Twips::from_pixels(1280.0),
            y_min: Twips::ZERO,
            y_max: Twips::from_pixels(800.0),
        },
        ..Header::default_with_swf_version(8)
    };
    let more = [Tag::DoAction(&script), Tag::ShowFrame];
    let tags: Vec<Tag<'_>> = tags.into_iter().chain(more).collect();
    swf::write_swf(&header, &tags, &mut root).unwrap();
    let player = PlayerBuilder::new()
        .with_movie(SwfMovieData::from_data(&root, "file:///root.swf".into(), None, None).unwrap())
        .with_autoplay(true)
        .with_viewport_dimensions(1280, 800, 1.0)
        .with_scale_mode(crate::StageScaleMode::NoScale, true)
        .with_align(crate::StageAlign::TOP | crate::StageAlign::LEFT, true)
        .build();
    {
        let mut player = player.lock().unwrap();
        player.preload(&mut ExecutionLimit::none());
        player.run_frame();
        player.mutate_with_update_context(install_readable_windows);
    }
    player
}
