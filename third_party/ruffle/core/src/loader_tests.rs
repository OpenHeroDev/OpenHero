//! Movies loaded into ActionScript 2 clips, as OpenHero needs them.
//! (OpenHero patch.) The two movies are written here, so no file is needed.

use crate::PlayerBuilder;
use crate::backend::navigator::{NullExecutor, NullNavigatorBackend};
use crate::external::{call_avm1_path, get_avm1_path};
use crate::limits::ExecutionLimit;
use crate::loader::LoaderStatus;
use crate::player::Player;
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
        Tag::PlaceObject(Box::new(PlaceObject {
            version: 2,
            action: PlaceObjectAction::Place(1),
            depth: 1,
            matrix: None,
            color_transform: None,
            ratio: None,
            name: Some(SwfStr::from_utf8_str("bar")),
            clip_depth: None,
            class_name: None,
            filters: None,
            background_color: None,
            blend_mode: None,
            clip_actions: None,
            has_image: false,
            is_bitmap_cached: None,
            is_visible: None,
            amf_data: None,
        })),
        Tag::ShowFrame,
    ]);
    movie(&tags)
}

/// Loads the child movie into `_root.window.target`, then runs `after`. When
/// `onLoadComplete` comes, `_root.arrived` is set and `_root.ready` says what
/// the movie's clip's `ready` is.
/// With `close_window`, the window goes once the child's file is there but
/// not read yet.
fn load_child(folder: &str, after: &[Action<'_>], close_window: bool) -> Arc<Mutex<Player>> {
    crate::loader::SCALEFORM_LOAD_ORDER.store(true, std::sync::atomic::Ordering::Relaxed);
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
