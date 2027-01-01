//! The editor is closed in every way, in a small movie made here. The movie has
//! SWTOR's names, and the HUD around it is the real one, on a renderer that
//! draws nothing.

use std::sync::Arc;
use std::time::Duration;

use ruffle_core::ViewportDimensions;
use ruffle_core::swf::avm1::types::{Action, DefineFunction, Value as Pushed};
use ruffle_core::swf::{self, SwfStr, Tag, Twips};
use ruffle_render::backend::null::NullRenderer;

use super::*;
use crate::backends::ClipboardBridge;
use crate::presets::Presets;
use crate::{FlashHud, GameData, HUD_ROOT, Mouse, Stage, Value};

// ---- The movie ----

type Code = Vec<Action<'static>>;

fn push(value: Pushed<'_>) -> Code {
    let mut out = Vec::new();
    swf::avm1::write::Writer::new(&mut out)
        .write_push(&[value])
        .unwrap();
    let mut reader = swf::avm1::read::Reader::new(out.leak());
    vec![reader.read_action().unwrap()]
}

fn text(s: &str) -> Code {
    push(Pushed::Str(SwfStr::from_utf8_str(s)))
}

fn number(n: f64) -> Code {
    push(Pushed::Double(n))
}

fn yes() -> Code {
    push(Pushed::Bool(true))
}

fn bytes(code: &[Action<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut writer = swf::avm1::write::Writer::new(&mut out);
    for action in code {
        writer.write_action(action).unwrap();
    }
    out
}

/// `a.b.c`.
fn at(path: &str) -> Code {
    let mut parts = path.split('.');
    let mut code = text(parts.next().unwrap());
    code.push(Action::GetVariable);
    for part in parts {
        code.extend(text(part));
        code.push(Action::GetMember);
    }
    code
}

fn set(object: &str, name: &str, value: Code) -> Code {
    [at(object), text(name), value, vec![Action::SetMember]].concat()
}

/// `object[name](args)`, and its answer is dropped.
fn call_by(object: &str, name: Code, args: &[Code]) -> Code {
    let mut code: Code = args.iter().rev().flatten().cloned().collect();
    code.extend(push(Pushed::Int(args.len() as i32)));
    code.extend(at(object));
    code.extend(name);
    code.extend([Action::CallMethod, Action::Pop]);
    code
}

fn call(object: &str, method: &str, args: &[Code]) -> Code {
    call_by(object, text(method), args)
}

fn function(params: &[&str], body: &[Code]) -> Code {
    let params = params
        .iter()
        .map(|p| SwfStr::from_utf8_str(p.to_string().leak()))
        .collect();
    vec![Action::DefineFunction(DefineFunction {
        name: SwfStr::from_utf8_str(""),
        params,
        actions: bytes(&body.concat()).leak(),
    })]
}

/// `new Object()` or `new Array()`.
fn new(class: &str) -> Code {
    [push(Pushed::Int(0)), text(class), vec![Action::NewObject]].concat()
}

/// A clip with a square of 30 pixels in it.
fn square(parent: &str, name: &str, depth: f64) -> Code {
    let clip = format!("{parent}.{name}");
    [
        call(parent, "createEmptyMovieClip", &[text(name), number(depth)]),
        call(&clip, "beginFill", &[number(255.0), number(100.0)]),
        call(&clip, "lineTo", &[number(30.0), number(0.0)]),
        call(&clip, "lineTo", &[number(30.0), number(30.0)]),
        call(&clip, "lineTo", &[number(0.0), number(30.0)]),
        call(&clip, "endFill", &[]),
    ]
    .concat()
}

/// The list of open windows.
const STACK: &str = "as.UI.Window.WindowManager.WindowManager.m_windowManager.m_openWindowStack";
/// The list of the HUD's parts.
const PARTS: &str = "as.UI.Window.LayoutManager.LayoutManager.m_layoutManager.m_layoutFrames";

/// Opens one of the movie's windows.
fn opens(id: &str) -> Code {
    let window = [
        set("_global", "made", new("Object")),
        set(
            "made",
            "getId",
            function(&[], &[text(id), vec![Action::Return]]),
        ),
        set(
            "made",
            "isVisible",
            function(&[], &[yes(), vec![Action::Return]]),
        ),
        call(STACK, "push", &[at("made")]),
    ];
    window.concat()
}

/// What the X of the editor does besides taking its window away.
#[derive(Debug, Clone, Copy, Default)]
struct X {
    /// The movie tells the host.
    says_so: bool,
    /// Another window comes up and stays.
    leaves_a_window: bool,
}

/// `ui_hud` with a quickbar and one window, the mailbox. The editor's X is in
/// the upper left corner.
fn ui_hud(x: X) -> Vec<u8> {
    let mut script = Code::new();
    for path in [
        "_global.api",
        "api.invokes",
        "api.invokes.invokeFunctions",
        "_global.as",
        "as.UI",
        "as.UI.Window",
        "as.UI.Window.WindowManager",
        "as.UI.Window.WindowManager.WindowManager",
        "as.UI.Window.WindowManager.WindowManager.m_windowManager",
        "as.UI.Window.LayoutManager",
        "as.UI.Window.LayoutManager.LayoutManager",
        "as.UI.Window.LayoutManager.LayoutManager.m_layoutManager",
        "_global.editor",
        "_global.events",
        "_global.bar",
        "bar.m_window",
    ] {
        let (inside, name) = path.rsplit_once('.').unwrap();
        script.extend(set(inside, name, new("Object")));
    }
    for list in [STACK, PARTS] {
        let (inside, name) = list.rsplit_once('.').unwrap();
        script.extend(set(inside, name, new("Array")));
    }
    script.extend(opens("Mail"));
    script.extend(square("_root", "quickbar", 10.0));
    script.extend(set("bar", "m_bucketName", text("QuickBar1")));
    script.extend(set("bar.m_window", "m_movieClip", at("_root.quickbar")));
    script.extend(call(PARTS, "push", &[at("bar")]));

    let gone = call("_root.EditLayoutWindow", "removeMovieClip", &[]);
    let mut clicked = vec![gone.clone()];
    if x.says_so {
        clicked.push(call(
            "flash.external.ExternalInterface",
            "call",
            &[text("cmdEditWindowClosed")],
        ));
    }
    if x.leaves_a_window {
        clicked.push(opens("JoinPanel"));
    }
    let button = "_root.EditLayoutWindow.EditLayoutWindow.mc_closeButton";
    let open = [
        square("_root", EDITOR, 50.0),
        call(
            "_root.EditLayoutWindow",
            "createEmptyMovieClip",
            &[text(EDITOR), number(1.0)],
        ),
        square(
            "_root.EditLayoutWindow.EditLayoutWindow",
            "mc_closeButton",
            1.0,
        ),
        set(button, "onRelease", function(&[], &clicked)),
    ];
    // Called by what the host says: true or false.
    script.extend(set("editor", "true", function(&[], &open)));
    script.extend(set("editor", "false", function(&[], &[gone])));
    script.extend(set(
        "events",
        "asInvokeOnToggleEditMode",
        function(&["on"], &[call_by("editor", at("on"), &[])]),
    ));
    script.extend(set(
        "api.invokes",
        "dispatchInvokeEvent",
        function(
            &["name", "args"],
            &[call_by("events", at("name"), &[at("args.0")])],
        ),
    ));
    // Escape closes the window on top.
    script.extend(set(
        "api.invokes.invokeFunctions",
        "onHandleGUICancel",
        function(&[], &[call(STACK, "pop", &[])]),
    ));

    let mut header = swf::Header::default_with_swf_version(8);
    header.frame_rate = swf::Fixed8::from_f32(30.0);
    header.stage_size = swf::Rectangle {
        x_min: Twips::ZERO,
        x_max: Twips::from_pixels(1280.0),
        y_min: Twips::ZERO,
        y_max: Twips::from_pixels(800.0),
    };
    let mut out = Vec::new();
    swf::write_swf(
        &header,
        &[Tag::DoAction(&bytes(&script)), Tag::ShowFrame],
        &mut out,
    )
    .unwrap();
    out
}

// ---- The HUD ----

/// The HUD with that movie, once it has started.
fn hud(name: &str, x: X) -> FlashHud {
    let folder = std::env::temp_dir().join(format!("openhero_editor_{name}"));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("Assets")).expect("a folder for the test");
    let install = tor_vfs::Install::open(&folder).expect("empty test install");
    let game = GameData::new(install);
    game.register_custom_movie(HUD_ROOT, Arc::new(ui_hud(x)));
    let screen = ViewportDimensions {
        width: 1280,
        height: 800,
        scale_factor: 1.0,
    };
    let mut hud = FlashHud::on_renderer(
        Box::new(NullRenderer::new(screen)),
        None,
        None,
        game,
        (1280, 800, 1.0),
        None,
        None,
        HUD_ROOT,
        ClipboardBridge::new(),
    )
    .expect("the HUD starts");
    {
        let mut bridge = hud.bridge.borrow_mut();
        bridge.presets = Presets::in_folder(&folder);
        bridge.answer("cmdGuiNumberOfComponentsToLoad", &[Value::Number(0.0)]);
    }
    wait(&mut hud, 20);
    assert_eq!(hud.stage(), Stage::Ready);
    hud
}

fn wait(hud: &mut FlashHud, ticks: u32) {
    for _ in 0..ticks {
        hud.tick(Duration::from_millis(33));
    }
}

fn host_wants(hud: &mut FlashHud, open: bool) {
    hud.invoke("asInvokeOnToggleEditMode", vec![Value::Bool(open)]);
}

fn click_the_x(hud: &mut FlashHud) {
    let (x, y) = (15.0, 15.0);
    hud.mouse(Mouse::Move { x, y });
    hud.mouse(Mouse::Down { x, y, right: false });
    hud.mouse(Mouse::Up { x, y, right: false });
}

/// How often the host was told since the last look that the editor is closed.
fn told(hud: &mut FlashHud) -> usize {
    let commands = hud.take_commands();
    let closed = |(name, _): &&(String, Vec<Value>)| name == "cmdEditWindowClosed";
    commands.iter().filter(closed).count()
}

fn show(hud: &mut FlashHud, clip: &str, on: bool) {
    hud.set(&format!("_root.{clip}"), "_visible", Value::Bool(on));
}

fn open_ids(hud: &mut FlashHud) -> Vec<String> {
    hud.open_windows().into_iter().map(|w| w.id).collect()
}

fn editor_is(hud: &FlashHud) -> Place {
    let mut player = hud.player.lock().unwrap();
    player.mutate_with_update_context(|ctx| place(ctx))
}

#[test]
fn the_host_hears_once_that_the_x_closed_the_editor() {
    for says_so in [false, true] {
        let mut hud = hud(
            &format!("x_{says_so}"),
            X {
                says_so,
                ..Default::default()
            },
        );
        for round in 0..2 {
            assert_eq!(editor_is(&hud), Place::Gone);
            host_wants(&mut hud, true);
            wait(&mut hud, 50);
            assert_eq!(editor_is(&hud), Place::OnScreen);
            assert_eq!(told(&mut hud), 0, "it is open");
            click_the_x(&mut hud);
            assert_eq!(editor_is(&hud), Place::Gone, "the X closes it");
            wait(&mut hud, 50);
            assert_eq!(told(&mut hud), 1, "says_so: {says_so}, round {round}");
            assert_eq!(open_ids(&mut hud), ["Mail"]);
        }
    }
}

/// Whatever stays open from the editor would keep the gamepad and the mouse.
#[test]
fn nothing_of_the_editor_stays_open_after_the_x() {
    for says_so in [false, true] {
        let mut hud = hud(
            &format!("rest_{says_so}"),
            X {
                says_so,
                leaves_a_window: true,
            },
        );
        host_wants(&mut hud, true);
        wait(&mut hud, 50);
        click_the_x(&mut hud);
        assert_eq!(open_ids(&mut hud), ["Mail", "JoinPanel"]);
        wait(&mut hud, 50);
        assert_eq!(open_ids(&mut hud), ["Mail"], "it was open before");
        assert_eq!(told(&mut hud), 1);
    }
}

#[test]
fn closing_it_with_b_or_start_is_not_taken_for_the_x() {
    let mut hud = hud("host", X::default());
    host_wants(&mut hud, true);
    wait(&mut hud, 50);
    host_wants(&mut hud, false);
    assert_eq!(editor_is(&hud), Place::Gone);
    wait(&mut hud, 50);
    assert_eq!(told(&mut hud), 0);
    assert_eq!(open_ids(&mut hud), ["Mail"]);
}

/// A conversation takes the whole HUD out of sight, and brings it back.
#[test]
fn an_editor_that_is_hidden_with_the_hud_is_still_open() {
    let mut hud = hud("hidden", X::default());
    host_wants(&mut hud, true);
    wait(&mut hud, 50);
    show(&mut hud, "quickbar", false);
    show(&mut hud, EDITOR, false);
    wait(&mut hud, 50);
    assert_eq!(editor_is(&hud), Place::Hidden);
    assert_eq!(told(&mut hud), 0);
    // With the HUD there, a window out of sight is a closed one.
    show(&mut hud, "quickbar", true);
    wait(&mut hud, 50);
    assert_eq!(told(&mut hud), 1);
}

// ---- What stays open ----

fn window(id: &str, kind: OpenKind) -> OpenWindow {
    OpenWindow {
        id: id.to_string(),
        kind,
        path: String::new(),
        clicked: true,
    }
}

/// What the watch wants in so many ticks, while these windows are open.
fn run(watch: &mut Watch, ticks: u32, there: bool, open: &[&OpenWindow]) -> Vec<Act> {
    let windows = || open.iter().map(|w| (*w).clone()).collect();
    (0..ticks)
        .filter_map(|_| watch.tick(false, there, windows))
        .collect()
}

#[test]
fn only_what_came_with_the_editor_is_closed_after_it() {
    let [mail, map, panel, own] =
        ["Mail", "WorldMap", "JoinPanel", EDITOR].map(|id| window(id, OpenKind::Window));
    let question = window("Quit", OpenKind::Dialog);
    let menu = window("ContextMenu", OpenKind::ContextMenu);
    let close = |w: &OpenWindow| vec![Act::Close(w.clone()); LOOKS.len()];
    for (left, wanted) in [
        // The mailbox was open before, and the player opened the map beside
        // the editor.
        (vec![&mail, &map], vec![]),
        (vec![&map, &mail, &panel], close(&panel)),
        // The movie may still count the editor itself as open.
        (vec![&mail, &own], close(&own)),
        (vec![&mail, &menu], close(&menu)),
        // The question is on top and wants its answer.
        (vec![&panel, &question], vec![]),
        (vec![], vec![]),
    ] {
        let mut watch = Watch::start(std::slice::from_ref(&mail));
        assert_eq!(run(&mut watch, OPENING, true, &[&mail, &own, &panel]), []);
        let open = [&mail, &own, &panel, &map];
        assert_eq!(run(&mut watch, 25, true, &open), []);
        assert_eq!(run(&mut watch, MISSING_FOR, false, &open), [Act::TellHost]);
        assert_eq!(run(&mut watch, 60, false, &left), wanted, "{left:?}");
        assert!(watch.is_over());
    }
}

#[test]
fn an_editor_that_never_came_up_was_not_closed() {
    let mut watch = Watch::start(&[]);
    assert_eq!(run(&mut watch, 200, false, &[]), []);
}
