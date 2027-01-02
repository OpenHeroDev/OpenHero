//! Movies loaded into ActionScript 2 clips, as OpenHero needs them.
//! (OpenHero patch.) The two movies are written here, so no file is needed.

use crate::PlayerBuilder;
use crate::backend::navigator::{NullExecutor, NullNavigatorBackend};
use crate::config::ScaleformConfig;
use crate::display_object::{DisplayObject, TDisplayObject, TDisplayObjectContainer};
use crate::external::{
    Value as HostValue, call_avm1_path, get_avm1_path, reveal_loaded_panel_windows, set_avm1_path,
};
use crate::limits::ExecutionLimit;
use crate::loader::LoaderStatus;
use crate::player::Player;
use crate::string::WStr;
use crate::tag_utils::SwfMovieData;
use std::sync::{Arc, Mutex};
use swf::avm1::types::{Action, DefineFunction, Value};
use swf::{ExportedAsset, Header, PlaceObject, PlaceObjectAction, Sprite, SwfStr, Tag};

/// The push is written, then read back, the only way to make one; its few
/// bytes are kept until the test ends.
fn push(value: Value<'_>) -> Action<'static> {
    let mut out = Vec::new();
    swf::avm1::write::Writer::new(&mut out)
        .write_push(&[value])
        .unwrap();
    swf::avm1::read::Reader::new(out.leak())
        .read_action()
        .unwrap()
}

fn text(s: &str) -> Action<'static> {
    push(Value::Str(SwfStr::from_utf8_str(s)))
}

fn number(n: i32) -> Action<'static> {
    push(Value::Int(n))
}

fn code(actions: &[Action<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut writer = swf::avm1::write::Writer::new(&mut out);
    for action in actions {
        writer.write_action(action).unwrap();
    }
    out
}

fn function<'a>(param: Option<&'a str>, actions: &'a [u8]) -> Action<'a> {
    Action::DefineFunction(DefineFunction {
        name: SwfStr::from_utf8_str(""),
        params: param.map(SwfStr::from_utf8_str).into_iter().collect(),
        actions,
    })
}

/// `object.method(args)`, its answer dropped. `args` are pushed last first.
fn call<'a>(
    object: &'a str,
    method: &'a str,
    args: Vec<Action<'a>>,
    count: i32,
) -> Vec<Action<'a>> {
    let mut out = args;
    out.extend([
        number(count),
        text(object),
        Action::GetVariable,
        text(method),
        Action::CallMethod,
        Action::Pop,
    ]);
    out
}

fn movie(tags: &[Tag<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    swf::write_swf(&Header::default_with_swf_version(8), tags, &mut out).unwrap();
    out
}

/// Puts the clip `id` on the timeline at depth 1. With `clip_depth` it is the
/// mask of a clip layer.
fn place(id: u16, name: &str, clip_depth: Option<u16>) -> Tag<'_> {
    Tag::PlaceObject(Box::new(PlaceObject {
        version: 2,
        action: PlaceObjectAction::Place(id),
        depth: 1,
        matrix: None,
        color_transform: None,
        ratio: None,
        name: Some(SwfStr::from_utf8_str(name)),
        clip_depth,
        class_name: None,
        filters: None,
        background_color: None,
        blend_mode: None,
        clip_actions: None,
        has_image: false,
        is_bitmap_cached: None,
        is_visible: None,
        amf_data: None,
    }))
}

/// A movie with one clip, `bar`, whose class `Bar` sets `ready` to 1 as it is
/// made and adds 1 in its `onLoad`, after `padding` clips nothing uses: enough
/// of them, and the movie takes more than one step to read.
fn child_movie(padding: u16) -> Vec<u8> {
    let constructor = code(&[
        text("this"),
        Action::GetVariable,
        text("ready"),
        number(1),
        Action::SetMember,
    ]);
    let on_load = code(&[
        text("this"),
        Action::GetVariable,
        text("ready"),
        text("this"),
        Action::GetVariable,
        text("ready"),
        Action::GetMember,
        number(1),
        Action::Add2,
        Action::SetMember,
    ]);
    let mut init = vec![
        text("_global"),
        Action::GetVariable,
        text("Bar"),
        function(None, &constructor),
        Action::SetMember,
        text("Bar"),
        Action::GetVariable,
        text("prototype"),
        Action::GetMember,
        text("onLoad"),
        function(None, &on_load),
        Action::SetMember,
    ];
    init.extend(call(
        "Object",
        "registerClass",
        vec![text("Bar"), Action::GetVariable, text("bar")],
        2,
    ));
    let init = code(&init);
    let sprite = |id| {
        Tag::DefineSprite(Sprite {
            id,
            num_frames: 1,
            tags: vec![Tag::ShowFrame],
        })
    };
    let mut tags: Vec<_> = (2..2 + padding).map(sprite).collect();
    tags.extend([
        sprite(1),
        Tag::ExportAssets(vec![ExportedAsset {
            id: 1,
            name: SwfStr::from_utf8_str("bar"),
        }]),
        Tag::DoInitAction {
            id: 1,
            action_data: &init,
        },
        place(1, "bar", None),
        Tag::ShowFrame,
    ]);
    movie(&tags)
}

/// The switch is set for one player only, because the tests run side by side
/// and some of them need a player without it.
fn scaleform() -> ScaleformConfig {
    ScaleformConfig {
        load_order: true,
        ..Default::default()
    }
}

/// Loads the child movie into `_root.window.target`, then runs `after`. When
/// `onLoadComplete` comes, `_root.arrived` is set and `_root.ready` says what
/// the movie's clip's `ready` is.
/// With `close_window`, the window goes once the child's file is there but
/// not read yet.
fn load_child(folder: &str, after: &[Action<'_>], close_window: bool) -> Arc<Mutex<Player>> {
    let dir = std::env::temp_dir().join(format!("{folder}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let padding = if close_window { 20_000 } else { 0 };
    std::fs::write(dir.join("child.swf"), child_movie(padding)).unwrap();

    let on_complete = code(&[
        text("_root"),
        Action::GetVariable,
        text("arrived"),
        number(1),
        Action::SetMember,
        text("_root"),
        Action::GetVariable,
        text("ready"),
        text("clip"),
        Action::GetVariable,
        text("bar"),
        Action::GetMember,
        text("ready"),
        Action::GetMember,
        Action::SetMember,
    ]);
    let mut script = vec![
        text("loader"),
        number(0),
        text("MovieClipLoader"),
        Action::NewObject,
        Action::SetVariable,
        text("listener"),
        number(0),
        text("Object"),
        Action::NewObject,
        Action::SetVariable,
        text("listener"),
        Action::GetVariable,
        text("onLoadComplete"),
        function(Some("clip"), &on_complete),
        Action::SetMember,
    ];
    script.extend(call(
        "loader",
        "addListener",
        vec![text("listener"), Action::GetVariable],
        1,
    ));
    script.extend(call(
        "_root",
        "createEmptyMovieClip",
        vec![number(1), text("window")],
        2,
    ));
    script.extend(call(
        "window",
        "createEmptyMovieClip",
        vec![number(1), text("target")],
        2,
    ));
    script.extend(call(
        "loader",
        "loadClip",
        vec![
            text("window.target"),
            Action::GetVariable,
            text("child.swf"),
        ],
        2,
    ));
    script.extend_from_slice(after);
    let script = code(&script);
    let root = movie(&[Tag::DoAction(&script), Tag::ShowFrame]);

    let mut executor = NullExecutor::new();
    let url = format!("file://{}/root.swf", dir.display());
    let player = PlayerBuilder::new()
        .with_navigator(NullNavigatorBackend::with_base_path(&dir, &executor).unwrap())
        .with_movie(SwfMovieData::from_data(&root, url, None, None).unwrap())
        .with_autoplay(true)
        .with_scaleform_config(scaleform())
        .build();
    let mut closed = false;
    for _ in 0..5 {
        executor.run();
        let mut player = player.lock().unwrap();
        if close_window && !closed {
            closed = player.mutate_with_update_context(|context| {
                let reading = context
                    .load_manager
                    .0
                    .values()
                    .any(|loader| loader.loader_status == LoaderStatus::Parsing);
                if reading {
                    call_avm1_path(context, "_root.window", "unloadMovie", Vec::new());
                }
                reading
            });
        }
        player.preload(&mut ExecutionLimit::none());
        player.run_frame();
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(closed, close_window, "the load was never caught half way");
    player
}

fn read(player: &Arc<Mutex<Player>>, path: &str, name: &str) -> Option<String> {
    let mut player = player.lock().unwrap();
    player.mutate_with_update_context(|context| get_avm1_path(context, path, name))
}

#[test]
fn loaded_clips_are_ready_before_on_load_complete() {
    let player = load_child("ruffle-load-order", &[], false);
    assert_eq!(
        read(&player, "_root", "ready").as_deref(),
        Some("Number(2.0)")
    );
}

#[test]
fn unloading_a_clip_calls_off_its_load() {
    let unload = call(
        "loader",
        "unloadClip",
        vec![text("window.target"), Action::GetVariable],
        1,
    );
    let player = load_child("ruffle-unload", &unload, false);
    assert_eq!(
        read(&player, "_root", "arrived").as_deref(),
        Some("Undefined")
    );
    assert_eq!(
        read(&player, "_root.window.target", "bar").as_deref(),
        Some("Undefined")
    );
}

#[test]
fn closing_a_window_calls_off_loads_inside_it() {
    let player = load_child("ruffle-close", &[], true);
    assert_eq!(
        read(&player, "_root", "arrived").as_deref(),
        Some("Undefined")
    );
}

/// `object.name = value`, where `object` is a path from `_root`, as in
/// `window.spin`.
fn set<'a>(object: &'a str, name: &'a str, value: Vec<Action<'a>>) -> Vec<Action<'a>> {
    let mut out = vec![text(object), Action::GetVariable, text(name)];
    out.extend(value);
    out.push(Action::SetMember);
    out
}

/// A player whose root holds `window`, and in it two attached clips:
/// - `spin` has 100 frames and adds 1 to its `count` in each onEnterFrame.
/// - `holder` has the clip `layer`, a copy of `spin` without the counter, as
///   the mask of a clip layer.
///
/// `_global.noInvisibleAdvance` gets the value `global`, if there is one.
/// `after` runs at the end of the root's script.
fn window_player(
    config: ScaleformConfig,
    global: Option<Action<'_>>,
    after: &[Action<'_>],
) -> Arc<Mutex<Player>> {
    let count_up = code(&[
        text("this"),
        Action::GetVariable,
        text("count"),
        text("this"),
        Action::GetVariable,
        text("count"),
        Action::GetMember,
        number(1),
        Action::Add2,
        Action::SetMember,
    ]);
    let attach = |name: &str| {
        call(
            "window",
            "attachMovie",
            vec![
                number(if name == "spin" { 1 } else { 2 }),
                text(name),
                text(name),
            ],
            3,
        )
    };

    let mut script = Vec::new();
    if let Some(value) = global {
        script.extend(set("_global", "noInvisibleAdvance", vec![value]));
    }
    script.extend(call(
        "_root",
        "createEmptyMovieClip",
        vec![number(1), text("window")],
        2,
    ));
    script.extend(attach("spin"));
    script.extend(attach("holder"));
    script.extend(set("window.spin", "count", vec![number(0)]));
    script.extend(set(
        "window.spin",
        "onEnterFrame",
        vec![function(None, &count_up)],
    ));
    script.extend_from_slice(after);
    let script = code(&script);

    let export = |id, name| ExportedAsset {
        id,
        name: SwfStr::from_utf8_str(name),
    };
    let root = movie(&[
        Tag::DefineSprite(Sprite {
            id: 1,
            num_frames: 100,
            tags: (0..100).map(|_| Tag::ShowFrame).collect(),
        }),
        Tag::DefineSprite(Sprite {
            id: 2,
            num_frames: 1,
            tags: vec![place(1, "layer", Some(5)), Tag::ShowFrame],
        }),
        Tag::ExportAssets(vec![export(1, "spin"), export(2, "holder")]),
        Tag::DoAction(&script),
        Tag::ShowFrame,
    ]);
    let url = "file:///window.swf".to_string();
    let player = PlayerBuilder::new()
        .with_movie(SwfMovieData::from_data(&root, url, None, None).unwrap())
        .with_autoplay(true)
        .with_scaleform_config(config)
        .build();
    run_frames(&player, 3);
    player
}

fn asks_for_it() -> Option<Action<'static>> {
    Some(push(Value::Bool(true)))
}

fn run_frames(player: &Arc<Mutex<Player>>, frames: usize) {
    let mut player = player.lock().unwrap();
    for _ in 0..frames {
        player.preload(&mut ExecutionLimit::none());
        player.run_frame();
    }
}

fn show(player: &Arc<Mutex<Player>>, path: &str, visible: bool) {
    let mut player = player.lock().unwrap();
    let found = player.mutate_with_update_context(|context| {
        set_avm1_path(context, path, "_visible", HostValue::Bool(visible))
    });
    assert!(found, "there is no {path}");
}

/// A number on the object at `path`. It is NaN, which equals nothing, when
/// there is no such number.
fn read_number(player: &Arc<Mutex<Player>>, path: &str, name: &str) -> f64 {
    read(player, path, name)
        .and_then(|value| {
            value
                .strip_prefix("Number(")?
                .strip_suffix(')')?
                .parse()
                .ok()
        })
        .unwrap_or(f64::NAN)
}

/// How many frames the clip at `path` moves on while the movie runs three.
fn frames_moved(player: &Arc<Mutex<Player>>, path: &str) -> f64 {
    let before = read_number(player, path, "_currentframe");
    run_frames(player, 3);
    read_number(player, path, "_currentframe") - before
}

/// The counter and the timeline frame of `spin`.
fn spin(player: &Arc<Mutex<Player>>) -> (f64, f64) {
    (
        read_number(player, "_root.window.spin", "count"),
        read_number(player, "_root.window.spin", "_currentframe"),
    )
}

#[test]
fn hidden_clip_stops_and_continues() {
    let player = window_player(scaleform(), asks_for_it(), &[]);
    let (count, frame) = spin(&player);
    assert!(count > 0.0 && frame > 1.0, "{count} {frame}");

    show(&player, "_root.window", false);
    run_frames(&player, 3);
    assert_eq!(spin(&player), (count, frame));

    // It goes on where it stopped and does not make up the missed frames.
    show(&player, "_root.window", true);
    run_frames(&player, 2);
    assert_eq!(spin(&player), (count + 2.0, frame + 2.0));

    // Its own `_visible` counts as well.
    show(&player, "_root.window.spin", false);
    run_frames(&player, 3);
    assert_eq!(spin(&player), (count + 2.0, frame + 2.0));
}

#[test]
fn transparent_clip_keeps_running() {
    let player = window_player(
        scaleform(),
        asks_for_it(),
        &set("window", "_alpha", vec![number(0)]),
    );
    let (count, frame) = spin(&player);
    run_frames(&player, 3);
    assert_eq!(spin(&player), (count + 3.0, frame + 3.0));
}

#[test]
fn hidden_clip_runs_when_the_movie_does_not_ask() {
    for global in [None, Some(push(Value::Bool(false)))] {
        let player = window_player(scaleform(), global, &[]);
        let (count, frame) = spin(&player);
        show(&player, "_root.window", false);
        run_frames(&player, 3);
        assert_eq!(spin(&player), (count + 3.0, frame + 3.0));
    }
}

#[test]
fn hidden_clip_runs_without_the_scaleform_switch() {
    let player = window_player(ScaleformConfig::default(), asks_for_it(), &[]);
    let (count, frame) = spin(&player);
    show(&player, "_root.window", false);
    run_frames(&player, 3);
    assert_eq!(spin(&player), (count + 3.0, frame + 3.0));
}

#[test]
fn hidden_clip_obeys_goto() {
    let player = window_player(scaleform(), asks_for_it(), &[]);
    show(&player, "_root.window", false);
    let (count, _) = spin(&player);
    player
        .lock()
        .unwrap()
        .mutate_with_update_context(|context| {
            call_avm1_path(
                context,
                "_root.window.spin",
                "gotoAndStop",
                vec![HostValue::Number(40.0)],
            );
        });
    assert_eq!(spin(&player), (count, 40.0));
    run_frames(&player, 3);
    assert_eq!(spin(&player), (count, 40.0));

    show(&player, "_root.window", true);
    run_frames(&player, 2);
    assert_eq!(spin(&player), (count + 2.0, 40.0));
}

/// A movie loaded into a hidden window still sets up its clips. `ready` is 1
/// after the constructor of `bar`, and 2 after its `onLoad`.
#[test]
fn hidden_clip_still_gets_on_load() {
    let mut hide = set(
        "_global",
        "noInvisibleAdvance",
        vec![push(Value::Bool(true))],
    );
    hide.extend(set("window", "_visible", vec![push(Value::Bool(false))]));
    let player = load_child("ruffle-hidden-load", &hide, false);
    assert_eq!(
        read(&player, "_root.window", "_visible").as_deref(),
        Some("Bool(false)")
    );
    assert_eq!(
        read(&player, "_root", "ready").as_deref(),
        Some("Number(2.0)")
    );
}

/// The same for a clip that a script attaches: it gets its `onLoad` and
/// stands on its first frame.
#[test]
fn clip_attached_under_a_hidden_clip_is_set_up() {
    let on_load = code(&[
        text("_root"),
        Action::GetVariable,
        text("loaded"),
        number(1),
        Action::SetMember,
    ]);
    let mut after = set("window", "_visible", vec![push(Value::Bool(false))]);
    after.extend(call(
        "window",
        "attachMovie",
        vec![number(3), text("late"), text("holder")],
        3,
    ));
    after.extend(set("window.late", "onLoad", vec![function(None, &on_load)]));
    let player = window_player(scaleform(), asks_for_it(), &after);
    assert_eq!(read_number(&player, "_root", "loaded"), 1.0);
    // `layer` is what the first frame of `holder` places.
    assert_eq!(
        read_number(&player, "_root.window.late.layer", "_currentframe"),
        1.0
    );
}

fn child_named<'gc>(parent: DisplayObject<'gc>, name: &str) -> Option<DisplayObject<'gc>> {
    parent
        .as_container()?
        .child_by_name(WStr::from_units(name.as_bytes()), true)
}

/// `unloadMovie` makes a clip new again, and only the frame loop runs it then.
/// That first run must come even while the clip is hidden.
#[test]
fn hidden_clip_never_misses_its_first_run() {
    let player = window_player(scaleform(), asks_for_it(), &[]);
    show(&player, "_root.window", false);
    let initialized = || {
        player
            .lock()
            .unwrap()
            .mutate_with_update_context(|context| {
                context
                    .stage
                    .root_clip()
                    .and_then(|root| child_named(root, "window"))
                    .and_then(|window| child_named(window, "spin"))
                    .and_then(|spin| spin.as_movie_clip())
                    .map(|spin| spin.initialized())
            })
    };
    assert_eq!(initialized(), Some(true));
    player
        .lock()
        .unwrap()
        .mutate_with_update_context(|context| {
            call_avm1_path(context, "_root.window.spin", "unloadMovie", Vec::new());
        });
    assert_eq!(initialized(), Some(false));
    run_frames(&player, 1);
    assert_eq!(initialized(), Some(true));
}

/// An invisible mask still cuts the picture, so it keeps moving, and so do
/// the clips inside it.
#[test]
fn hidden_mask_keeps_moving() {
    let mut mask = call(
        "_root",
        "createEmptyMovieClip",
        vec![number(2), text("content")],
        2,
    );
    mask.extend(call(
        "content",
        "setMask",
        vec![text("window"), Action::GetVariable],
        1,
    ));
    let player = window_player(scaleform(), asks_for_it(), &mask);
    show(&player, "_root.window", false);
    assert_eq!(frames_moved(&player, "_root.window.spin"), 3.0);

    // Without the mask it is an ordinary hidden clip.
    player
        .lock()
        .unwrap()
        .mutate_with_update_context(|context| {
            call_avm1_path(context, "_root.content", "setMask", vec![HostValue::Null]);
        });
    assert_eq!(frames_moved(&player, "_root.window.spin"), 0.0);
}

/// The mask of a clip layer is drawn with its parent, so it keeps moving
/// until the parent is hidden.
#[test]
fn hidden_clip_layer_mask_moves_with_its_parent() {
    let player = window_player(scaleform(), asks_for_it(), &[]);
    show(&player, "_root.window.holder.layer", false);
    assert_eq!(frames_moved(&player, "_root.window.holder.layer"), 3.0);

    show(&player, "_root.window", false);
    assert_eq!(frames_moved(&player, "_root.window.holder.layer"), 0.0);
}

/// SWTOR's own list of the windows that the host opens.
const HUD_WINDOWS: &str = "as.Loader.MainHudLoader.m_mainHudInstance._newWindows";

/// What SWTOR loads around the content of such a window: a clip `content` with
/// the close button, the bar that the window is moved by and the place of its
/// panels.
fn window_frame() -> Vec<u8> {
    let clip = |inside, depth, name| {
        let args = vec![number(depth), text(name)];
        call(inside, "createEmptyMovieClip", args, 2)
    };
    let mut script = clip("this", 1, "content");
    for (depth, part) in [(1, "btnClose"), (2, "hit"), (3, "panelGroup")] {
        script.extend(clip("this.content", depth, part));
    }
    movie(&[Tag::DoAction(&code(&script)), Tag::ShowFrame])
}

/// A HUD without a window. `_root.list(name)` puts the window in the clip
/// `name` into [`HUD_WINDOWS`].
fn hud(executor: &NullExecutor) -> Arc<Mutex<Player>> {
    let object = || vec![number(0), text("Object"), Action::NewObject];
    let member = |name| [text(name), Action::GetMember];
    let mut script = set("_global", "as", object());
    for (end, _) in HUD_WINDOWS.match_indices('.') {
        let rest = &HUD_WINDOWS[end + 1..];
        let name = rest.split('.').next().unwrap();
        script.extend(set(&HUD_WINDOWS[..end], name, object()));
    }
    let variable = |name| [text(name), Action::GetVariable];
    let named = |of| [variable(of), variable("name")].concat();
    let mut list = Vec::new();
    list.extend(named(HUD_WINDOWS));
    list.extend(object());
    list.push(Action::SetMember);
    list.extend(named(HUD_WINDOWS));
    list.extend([Action::GetMember, text("window")]);
    list.extend(named("_root"));
    list.push(Action::GetMember);
    list.extend(member("windowContainer"));
    list.extend(member("window"));
    list.push(Action::SetMember);
    let list = code(&list);
    script.extend(set("_root", "list", vec![function(Some("name"), &list)]));
    let script = code(&script);
    let root = movie(&[Tag::DoAction(&script), Tag::ShowFrame]);

    let files = |path: &std::path::Path| match path.file_name()?.to_str()? {
        "frame.swf" => Some(Arc::new(window_frame())),
        "log.swf" => Some(Arc::new(movie(&[Tag::ShowFrame]))),
        _ => None,
    };
    let navigator = NullNavigatorBackend::with_base_path(&std::env::temp_dir(), executor);
    let root = SwfMovieData::from_data(&root, "file:///root.swf".into(), None, None);
    let player = PlayerBuilder::new()
        .with_navigator(navigator.unwrap().with_local_files(Arc::new(files)))
        .with_movie(root.unwrap())
        .with_autoplay(true)
        .build();
    run_frames(&player, 1);
    player
}

/// The close button empties a window with `unloadMovie`, and the clip that the
/// window was in stays. That clip must not keep the frame and the mission log
/// in memory.
#[test]
fn a_window_emptied_by_its_close_button_leaves_memory() {
    const OPENED: usize = 60;
    let mut executor = NullExecutor::new();
    let player = hud(&executor);
    let run = |clip: &str, method: &str, args: Vec<HostValue>| {
        let mut player = player.lock().unwrap();
        player.mutate_with_update_context(|context| call_avm1_path(context, clip, method, args));
    };
    for n in 1..=OPENED {
        let mut clip = "_root".to_string();
        for name in [&*format!("log{n}"), "windowContainer", "window"] {
            let args = vec![name.to_string().into(), (n as f64).into()];
            run(&clip, "createEmptyMovieClip", args);
            clip = format!("{clip}.{name}");
        }
        for (inside, file) in [("", "frame.swf"), (".content.panelGroup", "log.swf")] {
            let args = vec![file.to_string().into()];
            run(&format!("{clip}{inside}"), "loadMovie", args);
            executor.run();
            run_frames(&player, 1);
        }
        run("_root", "list", vec![format!("log{n}").into()]);
        player
            .lock()
            .unwrap()
            .mutate_with_update_context(reveal_loaded_panel_windows);
        let bar = format!("{HUD_WINDOWS}.log{n}.m_dragAreaMC");
        for (part, name) in [
            (format!("{clip}.btnClose"), "btnClose"),
            (format!("{clip}.panelGroup"), "panelGroup"),
            (format!("{clip}.hit"), "hit"),
            (bar, "hit"),
        ] {
            let found = read(&player, &part, "_name").unwrap_or_default();
            assert!(found.contains(name), "{part} is {found}");
        }
        run(&clip, "unloadMovie", Vec::new());
        executor.run();
        run_frames(&player, 1);
    }

    // The player frees what nothing uses once no window is loading.
    std::thread::sleep(std::time::Duration::from_millis(800));
    run_frames(&player, 100);
    let left = ["frame.swf", "log.swf"].map(|file| {
        let mut player = player.lock().unwrap();
        player.mutate_with_update_context(|context| {
            let movies = context.library.known_movies(context.gc());
            movies.filter(|movie| movie.url().ends_with(file)).count()
        })
    });
    assert!(
        left.iter().all(|&left| left <= 1),
        "{left:?} of {OPENED} are left"
    );
}

/// A window with the text field `field` and the variable `who`, which is the
/// name of its file. Something outside of the window remembers a part of it.
/// That is what `by` says.
fn remembered_window(by: &str) -> Vec<u8> {
    let this = || vec![text("this"), Action::GetVariable];
    let who = code(&[text("who"), Action::GetVariable, Action::Return]);
    let keep = |what| call("_root.kept", "push", what, 1);
    let interval = |mut args: Vec<_>, count| {
        args.extend([number(count), text("setInterval"), Action::CallFunction]);
        args
    };
    let mut script = set("this", "who", vec![text(by)]);
    let size = [10, 10, 0, 0, 1].map(number).to_vec();
    let field = [size, vec![text("field")]].concat();
    script.extend(call("this", "createTextField", field, 6));
    script.extend(match by {
        "variable" => keep([this(), vec![text("field"), Action::GetMember]].concat()),
        "function" => keep(vec![function(None, &who)]),
        "timer" => interval(vec![number(60_000), function(None, &who)], 2),
        "method" => interval([vec![number(60_000), text("tick")], this()].concat(), 3),
        _ => Vec::new(),
    });
    movie(&[Tag::DoAction(&code(&script)), Tag::ShowFrame])
}

/// A root with the list `kept` and the variable `who`, for
/// [`remembered_window`]. `_root.ask()` puts the answer of the first function
/// in the list into `_root.answer`.
fn remembering_root(executor: &NullExecutor) -> Arc<Mutex<Player>> {
    let ask = [
        vec![text("_root"), Action::GetVariable, text("answer")],
        vec![number(0), text("_root.kept"), Action::GetVariable],
        vec![number(0), Action::CallMethod, Action::SetMember],
    ];
    let ask = code(&ask.concat());
    let mut script = set(
        "_root",
        "kept",
        vec![number(0), text("Array"), Action::NewObject],
    );
    script.extend(set("_root", "who", vec![text("root")]));
    script.extend(set("_root", "ask", vec![function(None, &ask)]));
    let root = movie(&[Tag::DoAction(&code(&script)), Tag::ShowFrame]);

    let files = |path: &std::path::Path| {
        let by = path.file_name()?.to_str()?.strip_suffix(".swf")?;
        Some(Arc::new(remembered_window(by)))
    };
    let navigator = NullNavigatorBackend::with_base_path(&std::env::temp_dir(), executor);
    let root = SwfMovieData::from_data(&root, "file:///root.swf".into(), None, None);
    let player = PlayerBuilder::new()
        .with_navigator(navigator.unwrap().with_local_files(Arc::new(files)))
        .with_movie(root.unwrap())
        .with_autoplay(true)
        .with_scaleform_config(scaleform())
        .build();
    run_frames(&player, 1);
    player
}

fn run(player: &Arc<Mutex<Player>>, clip: &str, method: &str, args: Vec<HostValue>) {
    let mut player = player.lock().unwrap();
    player.mutate_with_update_context(|context| call_avm1_path(context, clip, method, args));
}

/// Loads a [`remembered_window`] into the clip `name` of the root.
fn open(
    player: &Arc<Mutex<Player>>,
    executor: &mut NullExecutor,
    name: &str,
    depth: f64,
    by: &str,
) {
    let args = vec![name.to_string().into(), depth.into()];
    run(player, "_root", "createEmptyMovieClip", args);
    let clip = format!("_root.{name}");
    run(player, &clip, "loadMovie", vec![format!("{by}.swf").into()]);
    executor.run();
    run_frames(player, 1);
    let who = read(player, &clip, "who").unwrap_or_default();
    assert!(who.contains(by), "{clip}.who is {who}");
}

/// SWTOR's HUD remembers parts of its windows in variables, functions and
/// timers after the windows were closed. In Scaleform the windows leave memory
/// all the same.
#[test]
fn a_closed_window_that_scripts_remember_leaves_memory() {
    const OPENED: usize = 30;
    const WAYS: [&str; 4] = ["variable", "function", "timer", "method"];
    let mut executor = NullExecutor::new();
    let player = remembering_root(&executor);
    for n in 0..OPENED {
        for (way, by) in WAYS.into_iter().enumerate() {
            let depth = (n * WAYS.len() + way + 1) as f64;
            open(&player, &mut executor, "window", depth, by);
            run(&player, "_root.window", "removeMovieClip", Vec::new());
            run_frames(&player, 1);
        }
    }

    // The player frees what nothing uses once no window is loading.
    std::thread::sleep(std::time::Duration::from_millis(800));
    run_frames(&player, 100);
    let left = WAYS.map(|by| {
        let mut player = player.lock().unwrap();
        player.mutate_with_update_context(|context| {
            let movies = context.library.known_movies(context.gc());
            let file = format!("{by}.swf");
            (
                by,
                movies.filter(|movie| movie.url().ends_with(&file)).count(),
            )
        })
    });
    assert_eq!(left, WAYS.map(|by| (by, 0)), "of {OPENED} each");
}

/// A function that outlives its window does not see the window's variables. It
/// has those of the clip that calls it, right after the window was closed and
/// later.
#[test]
fn a_function_of_a_closed_window_answers_as_before() {
    let mut executor = NullExecutor::new();
    let player = remembering_root(&executor);
    let answer = || {
        run(&player, "_root", "ask", Vec::new());
        read(&player, "_root", "answer").unwrap_or_default()
    };
    open(&player, &mut executor, "window", 1.0, "function");
    let open = answer();
    assert!(open.contains("function"), "{open}");
    run(&player, "_root.window", "removeMovieClip", Vec::new());
    for _ in 0..4 {
        let closed = answer();
        assert!(closed.contains("root"), "{closed}");
        run_frames(&player, 1);
    }
}

/// A clip that gets another movie was emptied, but it did not leave.
#[test]
fn a_clip_with_another_movie_keeps_its_variables() {
    let mut executor = NullExecutor::new();
    let player = remembering_root(&executor);
    open(&player, &mut executor, "window", 1.0, "function");
    run(
        &player,
        "_root.window",
        "loadMovie",
        vec!["other.swf".to_string().into()],
    );
    executor.run();
    run_frames(&player, 5);
    for (path, name, expected) in [
        ("_root.window", "who", "other"),
        ("_root.window.field", "_name", "field"),
        ("_root.window.field", "_width", "10"),
    ] {
        let found = read(&player, path, name).unwrap_or_default();
        assert!(found.contains(expected), "{path}.{name} is {found}");
    }
}
