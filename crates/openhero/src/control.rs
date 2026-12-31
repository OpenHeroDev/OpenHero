//! Opt-in local Unix socket control bridge for automated testing and agent play.
//!
//! Enabled when `--control-socket <path>` or `OPENHERO_CONTROL_SOCKET=<path>`
//! is set. Each client connection speaks newline-delimited JSON: one request
//! object per line (`{"cmd": "..."}`), answered with one JSON line
//! (`{"ok": true, ...}` or `{"ok": false, "error": "..."}`).
//!
//! Every action drives the same [`input::Frame`], camera rig, conversation, and
//! movement paths a human player uses, without teleporting or bypassing rules.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

use bevy::input::gamepad::{
    RawGamepadAxisChangedEvent, RawGamepadButtonChangedEvent, RawGamepadEvent,
};
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use input::{Action, Frame};
use serde_json::{Value, json};
use viewer::Stage;
use viewer_hud::TalkScene as _;

#[cfg(feature = "flash_hud")]
use crate::flash;
use crate::menu_focus::{LiveTarget, MenuDevice, MenuFocus, MenuTargets, MenuWindows, OpenWindow};
use crate::{AreaLoad, Game, Picking, QuestIndex, Walk, act, name_of, spawner};

/// Resolve the control socket path from `--control-socket <path>` or
/// `OPENHERO_CONTROL_SOCKET`.
pub fn socket_path_from_env() -> Option<PathBuf> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--control-socket" {
            if let Some(val) = args.next()
                && !val.trim().is_empty()
            {
                return Some(PathBuf::from(val));
            }
        } else if let Some(val) = arg.strip_prefix("--control-socket=")
            && !val.trim().is_empty()
        {
            return Some(PathBuf::from(val));
        }
    }
    std::env::var("OPENHERO_CONTROL_SOCKET")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

pub struct ControlPlugin {
    pub socket_path: PathBuf,
}

impl Plugin for ControlPlugin {
    fn build(&self, app: &mut App) {
        match ControlBridge::bind(self.socket_path.clone()) {
            Ok(bridge) => {
                info!("control: listening on {}", bridge.socket_path.display());
                app.add_plugins(crate::lamp_snapshot::plugin);
                app.insert_resource(bridge).add_systems(
                    Update,
                    poll_control
                        .in_set(Stage::Input)
                        .after(crate::read_input)
                        .before(crate::interact),
                );
            }
            Err(err) => {
                error!(
                    "control: failed to bind {}: {err}",
                    self.socket_path.display()
                );
            }
        }
    }
}

struct PendingRequest {
    payload: Value,
    reply: SyncSender<Value>,
}

enum ActiveTask {
    Move {
        x: f32,
        y: f32,
        sprint: Option<bool>,
        walk: Option<bool>,
        until: Instant,
        reply: Option<SyncSender<Value>>,
    },
    WalkTo {
        waypoints: Vec<Vec3>,
        index: usize,
        tolerance: f32,
        sprint: Option<bool>,
        walk: Option<bool>,
        deadline: Instant,
        reply: SyncSender<Value>,
    },
    Wait {
        until: WaitCondition,
        started: Instant,
        deadline: Instant,
        reply: SyncSender<Value>,
    },
    Screenshot {
        path: PathBuf,
        deadline: Instant,
        reply: SyncSender<Value>,
    },
    Pad {
        /// When `after` goes to the gamepad.
        until: Instant,
        /// The end of the press, or nothing when it goes on.
        after: Vec<RawGamepadEvent>,
        /// The frames the menus still get before the answer.
        settle: u8,
        answer: Value,
        reply: SyncSender<Value>,
    },
    #[cfg(feature = "flash_hud")]
    UiDrag {
        from_x: f64,
        from_y: f64,
        to_x: f64,
        to_y: f64,
        step: u32,
        steps: u32,
        next_step: Instant,
        reply: SyncSender<Value>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WaitCondition {
    Ready,
    Talk,
    TalkWheel,
    TalkEnd,
    OutOfCombat,
    Idle,
}

impl WaitCondition {
    fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "ready" | "loaded" => Some(Self::Ready),
            "talk" | "conversation" => Some(Self::Talk),
            "talk_wheel" | "wheel" | "choices" => Some(Self::TalkWheel),
            "talk_end" | "no_talk" => Some(Self::TalkEnd),
            "out_of_combat" | "safe" => Some(Self::OutOfCombat),
            "idle" => Some(Self::Idle),
            _ => None,
        }
    }
}

#[derive(Resource)]
struct ControlBridge {
    socket_path: PathBuf,
    rx: std::sync::Mutex<Receiver<PendingRequest>>,
    active: Option<ActiveTask>,
    /// The made-up gamepad, from the first command that uses it on.
    pad: Option<Entity>,
}

impl Drop for ControlBridge {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

impl ControlBridge {
    fn bind(socket_path: PathBuf) -> std::io::Result<Self> {
        if let Some(parent) = socket_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        if socket_path.exists() {
            let _ = std::fs::remove_file(&socket_path);
        }
        let listener = UnixListener::bind(&socket_path)?;
        let (tx, rx) = mpsc::channel::<PendingRequest>();
        std::thread::Builder::new()
            .name("openhero-control".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else {
                        break;
                    };
                    let tx = tx.clone();
                    std::thread::spawn(move || handle_client(stream, tx));
                }
            })?;
        Ok(Self {
            socket_path,
            rx: std::sync::Mutex::new(rx),
            active: None,
            pad: None,
        })
    }
}

fn handle_client(stream: UnixStream, tx: mpsc::Sender<PendingRequest>) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let reader = BufReader::new(stream);
    for line in reader.lines() {
        let Ok(line) = line else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(trimmed) {
            Ok(payload) => {
                let (reply_tx, reply_rx) = mpsc::sync_channel::<Value>(1);
                if tx
                    .send(PendingRequest {
                        payload,
                        reply: reply_tx,
                    })
                    .is_err()
                {
                    json!({ "ok": false, "error": "client is shutting down" })
                } else {
                    reply_rx
                        .recv_timeout(Duration::from_secs(30))
                        .unwrap_or_else(|_| json!({ "ok": false, "error": "request timed out" }))
                }
            }
            Err(err) => json!({ "ok": false, "error": format!("invalid json: {err}") }),
        };
        if writeln!(writer, "{response}").is_err() || writer.flush().is_err() {
            break;
        }
    }
}

fn parse_action(name: &str, slot: Option<u8>) -> Option<Action> {
    if let Some(s) = slot {
        if (1..=12).contains(&s) {
            return Some(Action::Slot {
                bar: 0,
                slot: s - 1,
            });
        }
        return None;
    }
    match name.trim().to_ascii_lowercase().as_str() {
        "interact" => Some(Action::Interact),
        "attack" => Some(Action::Attack),
        "rotation" => Some(Action::Rotation),
        "jump" => Some(Action::Jump),
        "dodge" => Some(Action::Dodge),
        "block" => Some(Action::Block),
        "sprint" => Some(Action::Sprint),
        "walk" => Some(Action::Walk),
        "strafe_left" => Some(Action::StrafeLeft),
        "strafe_right" => Some(Action::StrafeRight),
        "turn_left" => Some(Action::TurnLeft),
        "turn_right" => Some(Action::TurnRight),
        "holster" => Some(Action::Holster),
        "sit" => Some(Action::Sit),
        "toggle_hud" => Some(Action::ToggleHud),
        "target_nearest" => Some(Action::TargetNearest),
        "target_next" => Some(Action::TargetNext),
        "target_previous" => Some(Action::TargetPrevious),
        "clear_target" => Some(Action::ClearTarget),
        "lock_target" => Some(Action::LockTarget),
        "toggle_action_camera" => Some(Action::ToggleActionCamera),
        "swap_shoulder" => Some(Action::SwapShoulder),
        "free_cursor" => Some(Action::FreeCursor),
        "bash" => Some(Action::Bash),
        "break_free" => Some(Action::BreakFree),
        "take_cover" => Some(Action::TakeCover),
        "bar_swap" => Some(Action::BarSwap),
        "ability_group" => Some(Action::AbilityGroup),
        "ability_wheel" => Some(Action::AbilityWheel),
        "tactical_pause" => Some(Action::TacticalPause),
        "order_cancel" => Some(Action::OrderCancel),
        "order_clear" => Some(Action::OrderClear),
        "order_first" => Some(Action::OrderFirst),
        "pick_previous" => Some(Action::PickPrevious),
        "pick_next" => Some(Action::PickNext),
        "pick_left" => Some(Action::PickLeft),
        "pick_right" => Some(Action::PickRight),
        "pick_use" => Some(Action::PickUse),
        "menu" => Some(Action::Menu),
        "map" => Some(Action::Map),
        "inventory" => Some(Action::Inventory),
        "character_sheet" => Some(Action::CharacterSheet),
        "abilities" => Some(Action::Abilities),
        "mission_log" => Some(Action::MissionLog),
        "companions" => Some(Action::Companions),
        "mail" => Some(Action::Mail),
        "codex" => Some(Action::Codex),
        "collections" => Some(Action::Collections),
        "crew_skills" => Some(Action::CrewSkills),
        "preferences" => Some(Action::Preferences),
        "window_ring" => Some(Action::WindowRing),
        s if s.starts_with("slot_") || s.starts_with("slot") => {
            let digits = s.trim_start_matches("slot").trim_start_matches('_');
            let n: u8 = digits.parse().ok()?;
            if (1..=12).contains(&n) {
                Some(Action::Slot {
                    bar: 0,
                    slot: n - 1,
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Whether an action opens a window. The interface takes these out of
/// `Game::frame` at the start of the next frame, and `act` ignores them.
fn opens_window(action: Action) -> bool {
    matches!(
        action,
        Action::Map
            | Action::Inventory
            | Action::CharacterSheet
            | Action::Abilities
            | Action::MissionLog
            | Action::Companions
            | Action::Mail
            | Action::Codex
            | Action::Collections
            | Action::CrewSkills
            | Action::Preferences
            | Action::WindowRing
    )
}

/// How many frames pass between the last input of a gamepad command and its
/// answer. The gamepad hears of the input in the next frame and the windows
/// act on it. What they changed is in the menu focus after that.
const PAD_SETTLE_FRAMES: u8 = 4;

/// The longest press in milliseconds. A client waits 30 seconds for an answer.
const PAD_HOLD_LIMIT: u64 = 25_000;

/// A gamepad button by its Xbox name, or by its place on the gamepad.
fn parse_pad_button(name: &str) -> Option<GamepadButton> {
    use GamepadButton as B;
    let name = name.trim().to_ascii_lowercase().replace('-', "_");
    Some(match name.as_str() {
        "a" | "south" => B::South,
        "b" | "east" => B::East,
        "x" | "west" => B::West,
        "y" | "north" => B::North,
        "lb" | "left_bumper" => B::LeftTrigger,
        "rb" | "right_bumper" => B::RightTrigger,
        "lt" | "left_trigger" => B::LeftTrigger2,
        "rt" | "right_trigger" => B::RightTrigger2,
        "select" | "view" => B::Select,
        "start" | "menu" => B::Start,
        "ls" | "left_stick" => B::LeftThumb,
        "rs" | "right_stick" => B::RightThumb,
        "up" | "dpad_up" => B::DPadUp,
        "down" | "dpad_down" => B::DPadDown,
        "left" | "dpad_left" => B::DPadLeft,
        "right" | "dpad_right" => B::DPadRight,
        _ => return None,
    })
}

/// What a gamepad command does: `now` at once, and `after` when `hold` is
/// over.
#[derive(Debug, Clone, PartialEq)]
struct PadOrder {
    now: Vec<RawGamepadEvent>,
    after: Vec<RawGamepadEvent>,
    hold: Duration,
}

/// Reads `pad_press`, `pad_down`, `pad_up` and `pad_stick`.
fn parse_pad_order(cmd: &str, payload: &Value, pad: Entity) -> Result<PadOrder, String> {
    let hold = match payload.get("hold_ms") {
        None | Some(Value::Null) => None,
        Some(ms) => Some(ms.as_u64().ok_or("hold_ms has to be a whole number")?),
    };
    let time = Duration::from_millis(hold.unwrap_or(0).min(PAD_HOLD_LIMIT));
    if cmd == "pad_stick" {
        let axes = match payload.get("stick").and_then(Value::as_str) {
            Some("left") => [GamepadAxis::LeftStickX, GamepadAxis::LeftStickY],
            Some("right") => [GamepadAxis::RightStickX, GamepadAxis::RightStickY],
            _ => return Err("pad_stick requires stick 'left' or 'right'".to_string()),
        };
        let part = |name: &str| payload.get(name).and_then(Value::as_f64);
        let (Some(x), Some(y)) = (part("x"), part("y")) else {
            return Err("pad_stick requires numeric x and y".to_string());
        };
        let tilt = |x: f64, y: f64| -> Vec<RawGamepadEvent> {
            axes.into_iter()
                .zip([x, y])
                .map(|(axis, v)| {
                    let v = v.clamp(-1.0, 1.0) as f32;
                    RawGamepadEvent::Axis(RawGamepadAxisChangedEvent::new(pad, axis, v))
                })
                .collect()
        };
        return Ok(PadOrder {
            now: tilt(x, y),
            // Without a time the stick stays where it is.
            after: hold.map_or(Vec::new(), |_| tilt(0.0, 0.0)),
            hold: time,
        });
    }
    let name = payload.get("button").and_then(Value::as_str).unwrap_or("");
    let button = parse_pad_button(name).ok_or_else(|| format!("unknown button '{name}'"))?;
    let travel = |v: f32| {
        vec![RawGamepadEvent::Button(RawGamepadButtonChangedEvent::new(
            pad, button, v,
        ))]
    };
    let (now, after) = match cmd {
        "pad_press" => (travel(1.0), travel(0.0)),
        "pad_down" => (travel(1.0), Vec::new()),
        "pad_up" => (travel(0.0), Vec::new()),
        _ => return Err(format!("unknown cmd '{cmd}'")),
    };
    let hold = if after.is_empty() {
        Duration::ZERO
    } else {
        time
    };
    Ok(PadOrder { now, after, hold })
}

/// The gamepad commands' way to the gamepad, and what the menus make of it.
/// The gamepad is an entity with Bevy's own component, and Bevy itself turns
/// the raw events into its buttons. Everything after that is as with a real
/// one.
#[derive(bevy::ecs::system::SystemParam)]
struct PadControl<'w> {
    raw: MessageWriter<'w, RawGamepadEvent>,
    focus: Res<'w, MenuFocus>,
    windows: Res<'w, MenuWindows>,
    targets: Res<'w, MenuTargets>,
}

/// A place in physical pixels.
fn rect_json(rect: Rect) -> Value {
    json!({
        "x": rect.min.x,
        "y": rect.min.y,
        "width": rect.width(),
        "height": rect.height(),
        "center": [rect.center().x, rect.center().y],
    })
}

fn target_json(target: &LiveTarget) -> Value {
    json!({
        "id": target.key.id.as_str(),
        "list": target.list.as_deref(),
        "rect": rect_json(target.rect),
        "shown": target.is_shown(),
        "ignored": target.marks.ignored,
        "drop_only": target.marks.drop_only,
        "click": target.actions.click.as_deref(),
        "second": target.actions.second.as_deref(),
        "options": target.actions.options.as_deref(),
        "drag": target.actions.drag,
        "text": target.actions.text,
        "adjust": target.actions.adjust.is_some(),
    })
}

fn window_json(window: &OpenWindow) -> Value {
    json!({
        "id": window.id.as_str(),
        "layer": format!("{:?}", window.layer).to_ascii_lowercase(),
        "modal": window.layer.is_modal(),
        "rect": window.rect.map(rect_json),
    })
}

/// The state of the menu focus. The highest window comes first.
fn menu_focus_json(focus: &MenuFocus, windows: &MenuWindows, targets: &MenuTargets) -> Value {
    let open: Vec<Value> = windows.iter().rev().map(window_json).collect();
    let top = windows.top();
    let of_top: Vec<Value> = targets
        .live()
        .iter()
        .filter(|t| top.is_some_and(|w| w.id == t.key.window))
        .map(target_json)
        .collect();
    json!({
        "ok": true,
        "device": match focus.device() {
            MenuDevice::Mouse => "mouse",
            MenuDevice::Pad => "gamepad",
        },
        "has_pad": focus.has_pad(),
        "shown": focus.is_shown(),
        "waits_for_start": focus.waits_for_start(),
        "focus": {
            "window": focus.window().map(|w| w.as_str()),
            "target": focus.target().map(|t| t.id.as_str()),
            "rect": focus.rect().map(rect_json),
        },
        "windows": open,
        "top": top.map(|w| w.id.as_str()),
        "targets": of_top,
    })
}

fn player_feet(game: &Game, walk: &Walk) -> Vec3 {
    walk.feet(&game.world).unwrap_or_else(|| {
        game.world
            .unit(viewer::PLAYER)
            .map_or(Vec3::ZERO, |u| viewer::to_bevy(u.position))
    })
}

fn in_combat(game: &Game) -> bool {
    game.world.unit(viewer::PLAYER).is_some_and(|me| {
        me.target
            .is_some_and(|t| game.world.unit(t).is_some_and(|u| u.hostile && u.alive()))
    })
}

fn build_state_json(
    game: &Game,
    walk: &Walk,
    area: Option<&viewer::AreaPlay>,
    quest_index: Option<&QuestIndex>,
    loading: bool,
) -> Value {
    let feet = player_feet(game, walk);
    let me = game.world.unit(viewer::PLAYER);
    let player = me.map(|u| {
        json!({
            "position": [feet.x, feet.y, feet.z],
            "facing": game.facing,
            "yaw": game.rig.yaw,
            "pitch": game.rig.pitch,
            "hp": u.hp as f64 / 100.0,
            "max_hp": u.max_hp as f64 / 100.0,
            "resource": u.resource.current as f64 / 100.0,
            "max_resource": u.resource.max as f64 / 100.0,
            "alive": u.alive(),
            "sprinting": game.sprinting,
            "walking": game.walking,
            "in_combat": in_combat(game),
            "target_id": u.target.map(|t| t.0),
            "loadout": game.menu.gameplay.loadout_name(),
            "discipline": game.menu.gameplay.discipline_label(),
        })
    });

    let bar: Vec<Value> = game
        .bar
        .iter()
        .enumerate()
        .map(|(i, &id)| {
            let def = game.world.ability(id);
            let cd = game.world.cooldown_of(viewer::PLAYER, id);
            let cooldown_ms = cd.map_or(0, |(ends, _)| ends.saturating_sub(game.world.now));
            json!({
                "slot": i + 1,
                "name": name_of(id),
                "ready": cooldown_ms == 0,
                "cooldown_ms": cooldown_ms,
                "range_m": def.map_or(0.0, |d| d.range as f64 / 100.0),
            })
        })
        .collect();

    let mut npcs: Vec<(f32, Value)> = game
        .npcs
        .iter()
        .map(|npc| {
            let pos = viewer::to_bevy(npc.position);
            let dist = feet.distance(pos);
            (
                dist,
                json!({
                    "name": npc.name,
                    "position": [pos.x, pos.y, pos.z],
                    "distance": dist,
                    "has_conversation": npc.conversation.is_some(),
                }),
            )
        })
        .collect();
    npcs.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut foes: Vec<(f32, Value)> = game
        .foe_names
        .iter()
        .filter_map(|(&id, name)| {
            let u = game.world.unit(id)?;
            let pos = walk
                .foes
                .get(&id)
                .map(|f| viewer::area_to_bevy(f.motion.feet))
                .unwrap_or_else(|| viewer::to_bevy(u.position));
            let dist = feet.distance(pos);
            Some((
                dist,
                json!({
                    "id": id.0,
                    "name": name,
                    "position": [pos.x, pos.y, pos.z],
                    "distance": dist,
                    "hp": u.hp as f64 / 100.0,
                    "max_hp": u.max_hp as f64 / 100.0,
                    "alive": u.alive(),
                }),
            ))
        })
        .collect();
    foes.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut quests = Vec::new();
    for (qid, progress) in game.world.quests.iter() {
        let sim::quests::Progress::At(step_num) = progress else {
            continue;
        };
        let meta = quest_index
            .and_then(|qi| qi.missions.as_ref())
            .and_then(|ms| ms.get(qid));
        let (title, tasks) = match meta {
            Some(m) => {
                let tasks: Vec<Value> = m
                    .tasks_at(step_num)
                    .iter()
                    .map(|t| {
                        let cur = game.world.quests.task_count(qid, t.key);
                        let done = t.count > 0 && cur >= t.count;
                        json!({
                            "text": t.text.clone().unwrap_or_else(|| format!("Objective {}", t.number)),
                            "count": cur,
                            "goal": t.count,
                            "done": done,
                        })
                    })
                    .collect();
                (m.label().to_string(), tasks)
            }
            None => (format!("Quest {qid:016x}"), Vec::new()),
        };
        quests.push(json!({
            "id": format!("0x{qid:016x}"),
            "title": title,
            "step": step_num,
            "tasks": tasks,
        }));
    }

    let talk = game.talk.as_ref().map(|t| {
        let scene = t.scene();
        let choices: Vec<Value> = if t.wheel_visible() {
            scene
                .choices
                .iter()
                .enumerate()
                .map(|(i, text)| json!({ "index": i + 1, "text": text }))
                .collect()
        } else {
            Vec::new()
        };
        json!({
            "active": true,
            "speaker": scene.speaker,
            "line": scene.line,
            "wheel_visible": t.wheel_visible(),
            "ended": t.walk.ended(),
            "choices": choices,
        })
    });

    json!({
        "ok": true,
        "loading": loading,
        "area": area.map(|a| json!({ "id": a.id, "name": a.area.name })),
        "player": player,
        "bar": bar,
        "npcs": npcs.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
        "foes": foes.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
        "quests": quests,
        "talk": talk,
        "ui": {
            "menu_open": game.menu.open,
            "creating": game.creating,
            "flash_hud": game.flash_hud,
            "flash_prefs_open": game.flash_prefs_open,
        },
    })
}

fn check_wait_condition(cond: WaitCondition, game: &Game, loading: bool) -> bool {
    match cond {
        WaitCondition::Ready => !loading,
        WaitCondition::Talk => game.talk.is_some(),
        WaitCondition::TalkWheel => game.talk.as_ref().is_some_and(|t| t.wheel_visible()),
        WaitCondition::TalkEnd => game.talk.is_none(),
        WaitCondition::OutOfCombat => !in_combat(game),
        WaitCondition::Idle => game.movement == (0.0, 0.0),
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct FxInspect<'w, 's> {
    instances: Query<'w, 's, &'static viewer_fx::fx::FxInstance>,
    meshes: Query<'w, 's, (), With<viewer_fx::fx::FxTimedMesh>>,
    lights: Query<'w, 's, (), With<viewer_fx::fx::FxPointLight>>,
    beams: Query<'w, 's, (), With<viewer_fx::fx::FxBeam>>,
    particle_systems: Query<'w, 's, &'static viewer_fx::fx::FxParticleSystem>,
    budget: Res<'w, viewer_fx::fx_budget::FxRelevanceBudget>,
    blasters: Res<'w, viewer_fx::blaster::BlasterBatchSystem>,
    oracle: Res<'w, viewer_fx::projectile_oracle::ProjectileOracle>,
    accum_trails: Res<'w, viewer_fx::fx_batches::FxAccumTrailState>,
}

#[allow(clippy::too_many_arguments)]
fn poll_control(
    mut commands: Commands,
    mut bridge: ResMut<ControlBridge>,
    mut game: ResMut<Game>,
    walk: Res<Walk>,
    area: Option<Res<viewer::AreaPlay>>,
    quest_index: Option<Res<QuestIndex>>,
    enemy_list: Option<Res<spawner::EnemyList>>,
    picker_res: Option<Res<viewer::chooser::Picker>>,
    #[cfg(feature = "flash_hud")] mut overlay: Option<ResMut<flash::Overlay>>,
    area_load: Option<Res<AreaLoad>>,
    picking: Option<Res<Picking>>,
    fx_inspect: FxInspect,
    mut pads: PadControl,
    mut exit: MessageWriter<AppExit>,
) {
    let loading = area_load.is_some() || picking.is_some();

    // 1. Step any active multi-frame task first.
    let mut finished = false;
    if let Some(task) = bridge.active.as_mut() {
        match task {
            ActiveTask::Move {
                x,
                y,
                sprint,
                walk: walk_flag,
                until,
                ..
            } => {
                if let Some(s) = *sprint {
                    game.sprinting = s;
                }
                if let Some(w) = *walk_flag {
                    game.walking = w;
                }
                if Instant::now() >= *until {
                    game.movement = (0.0, 0.0);
                    finished = true;
                } else {
                    game.movement = (*x, *y);
                }
            }
            ActiveTask::WalkTo {
                waypoints,
                index,
                tolerance,
                sprint,
                walk: walk_flag,
                deadline,
                ..
            } => {
                if let Some(s) = *sprint {
                    game.sprinting = s;
                }
                if let Some(w) = *walk_flag {
                    game.walking = w;
                }
                let feet = player_feet(&game, &walk);
                while *index + 1 < waypoints.len() {
                    let wp = waypoints[*index];
                    let hdist = ((wp.x - feet.x).powi(2) + (wp.z - feet.z).powi(2)).sqrt();
                    if hdist <= 1.25 && (wp.y - feet.y).abs() <= 2.2 {
                        *index += 1;
                    } else {
                        break;
                    }
                }
                if let Some(&wp) = waypoints.get(*index) {
                    let is_last = *index + 1 >= waypoints.len();
                    let dx = wp.x - feet.x;
                    let dz = wp.z - feet.z;
                    let dist = (dx * dx + dz * dz).sqrt();
                    let reached_final =
                        is_last && dist <= *tolerance && (wp.y - feet.y).abs() <= 2.5;
                    if reached_final || Instant::now() >= *deadline {
                        game.movement = (0.0, 0.0);
                        finished = true;
                    } else {
                        // `game.movement` is in sim horizontal space (+x = Bevy +x,
                        // +y = Bevy -z), so steer directly toward the active waypoint.
                        let mx = dx / dist.max(1e-4);
                        let my = -dz / dist.max(1e-4);
                        let facing = mx.atan2(my);
                        game.facing = facing;
                        game.rig.yaw = -facing;
                        game.movement = (mx, my);
                    }
                } else {
                    game.movement = (0.0, 0.0);
                    finished = true;
                }
            }
            ActiveTask::Wait {
                until, deadline, ..
            } => {
                if check_wait_condition(*until, &game, loading) || Instant::now() >= *deadline {
                    finished = true;
                }
            }
            ActiveTask::Screenshot { path, deadline, .. } => {
                let ready = std::fs::metadata(path).is_ok_and(|m| m.len() > 0);
                if ready || Instant::now() >= *deadline {
                    finished = true;
                }
            }
            ActiveTask::Pad {
                until,
                after,
                settle,
                ..
            } => {
                if !after.is_empty() {
                    // The press is at least one frame old here.
                    if Instant::now() >= *until {
                        pads.raw.write_batch(std::mem::take(after));
                    }
                } else if *settle > 0 {
                    *settle -= 1;
                } else {
                    finished = true;
                }
            }
            #[cfg(feature = "flash_hud")]
            ActiveTask::UiDrag {
                from_x,
                from_y,
                to_x,
                to_y,
                step,
                steps,
                next_step,
                ..
            } => {
                if let Some(o) = overlay.as_deref_mut() {
                    o.synthetic_mouse_until = Some(Instant::now() + Duration::from_millis(500));
                    let now = Instant::now();
                    if now >= *next_step {
                        if *step == 0 {
                            o.thread.mouse(flash_hud::Mouse::Move {
                                x: *from_x,
                                y: *from_y,
                            });
                        } else if *step == 1 {
                            o.thread.mouse(flash_hud::Mouse::Down {
                                x: *from_x,
                                y: *from_y,
                                right: false,
                            });
                        } else if *step <= *steps + 1 {
                            let t = (*step - 1) as f64 / (*steps).max(1) as f64;
                            let x = *from_x + (*to_x - *from_x) * t;
                            let y = *from_y + (*to_y - *from_y) * t;
                            o.thread.mouse(flash_hud::Mouse::Move { x, y });
                        } else {
                            o.thread.mouse(flash_hud::Mouse::Up {
                                x: *to_x,
                                y: *to_y,
                                right: false,
                            });
                            finished = true;
                        }
                        *step += 1;
                        *next_step = now + Duration::from_millis(20);
                    }
                } else {
                    finished = true;
                }
            }
        }
    }

    if finished && let Some(task) = bridge.active.take() {
        let feet = player_feet(&game, &walk);
        match task {
            ActiveTask::Move { reply, .. } => {
                if let Some(reply) = reply {
                    let _ = reply.send(json!({
                        "ok": true,
                        "position": [feet.x, feet.y, feet.z],
                    }));
                }
            }
            ActiveTask::WalkTo {
                waypoints,
                tolerance,
                reply,
                ..
            } => {
                let goal = waypoints.last().copied().unwrap_or(feet);
                let dist = feet.distance(goal);
                let hdist = ((goal.x - feet.x).powi(2) + (goal.z - feet.z).powi(2)).sqrt();
                let arrived = hdist <= tolerance && (goal.y - feet.y).abs() <= 2.5;
                let _ = reply.send(json!({
                    "ok": true,
                    "arrived": arrived,
                    "distance": dist,
                    "path_len": waypoints.len(),
                    "position": [feet.x, feet.y, feet.z],
                }));
            }
            ActiveTask::Wait {
                until,
                started,
                reply,
                ..
            } => {
                let matched = check_wait_condition(until, &game, loading);
                let _ = reply.send(json!({
                    "ok": true,
                    "matched": matched,
                    "elapsed_ms": started.elapsed().as_millis() as u64,
                }));
            }
            ActiveTask::Screenshot { path, reply, .. } => {
                let saved = std::fs::metadata(&path).is_ok_and(|m| m.len() > 0);
                let _ = reply.send(json!({
                    "ok": saved,
                    "path": path.display().to_string(),
                    "error": if saved { Value::Null } else { Value::String("screenshot timed out".into()) },
                }));
            }
            ActiveTask::Pad { answer, reply, .. } => {
                let _ = reply.send(answer);
            }
            #[cfg(feature = "flash_hud")]
            ActiveTask::UiDrag {
                from_x,
                from_y,
                to_x,
                to_y,
                reply,
                ..
            } => {
                let _ = reply.send(json!({
                    "ok": true,
                    "from": [from_x, from_y],
                    "to": [to_x, to_y],
                }));
            }
        }
    }

    // 2. Drain pending requests while no blocking task is active.
    while bridge.active.is_none() {
        let next = bridge.rx.lock().ok().and_then(|rx| rx.try_recv().ok());
        let Some(req) = next else {
            break;
        };
        let cmd = req.payload.get("cmd").and_then(Value::as_str).unwrap_or("");
        match cmd {
            "ping" => {
                let _ = req.reply.send(json!({ "ok": true, "pong": true }));
            }
            "state" => {
                let snap = build_state_json(
                    &game,
                    &walk,
                    area.as_deref(),
                    quest_index.as_deref(),
                    loading,
                );
                let _ = req.reply.send(snap);
            }
            "look" => {
                if let Some(yaw) = req.payload.get("yaw").and_then(Value::as_f64) {
                    game.rig.yaw = yaw as f32;
                    game.facing = yaw as f32;
                }
                if let Some(dy) = req.payload.get("delta_yaw").and_then(Value::as_f64) {
                    game.rig.yaw += dy as f32;
                    game.facing = game.rig.yaw;
                }
                if let Some(pitch) = req.payload.get("pitch").and_then(Value::as_f64) {
                    game.rig.pitch = (pitch as f32).clamp(-1.4, 1.4);
                }
                if let Some(dp) = req.payload.get("delta_pitch").and_then(Value::as_f64) {
                    game.rig.pitch = (game.rig.pitch + dp as f32).clamp(-1.4, 1.4);
                }
                let _ = req.reply.send(json!({
                    "ok": true,
                    "yaw": game.rig.yaw,
                    "pitch": game.rig.pitch,
                }));
            }
            "move" => {
                let x = req.payload.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let y = req.payload.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let duration_ms = req
                    .payload
                    .get("duration_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(250)
                    .min(10_000);
                let sprint = req.payload.get("sprint").and_then(Value::as_bool);
                let walk_flag = req.payload.get("walk").and_then(Value::as_bool);
                let wait = req
                    .payload
                    .get("wait")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let until = Instant::now() + Duration::from_millis(duration_ms);
                if wait {
                    bridge.active = Some(ActiveTask::Move {
                        x,
                        y,
                        sprint,
                        walk: walk_flag,
                        until,
                        reply: Some(req.reply),
                    });
                } else {
                    bridge.active = Some(ActiveTask::Move {
                        x,
                        y,
                        sprint,
                        walk: walk_flag,
                        until,
                        reply: None,
                    });
                    let _ = req.reply.send(json!({ "ok": true }));
                }
            }
            "walk_to" => {
                let feet = player_feet(&game, &walk);
                let goal = if let Some(npc_q) = req.payload.get("npc").and_then(Value::as_str) {
                    let q = npc_q.trim().to_ascii_lowercase();
                    let found = game
                        .npcs
                        .iter()
                        .find(|n| n.name.to_ascii_lowercase() == q)
                        .or_else(|| {
                            game.npcs
                                .iter()
                                .find(|n| n.name.to_ascii_lowercase().contains(&q))
                        });
                    let Some(npc) = found else {
                        let _ = req.reply.send(json!({
                            "ok": false,
                            "error": format!("no NPC matching '{npc_q}'"),
                        }));
                        continue;
                    };
                    viewer::to_bevy(npc.position)
                } else {
                    let Some(tx) = req.payload.get("x").and_then(Value::as_f64) else {
                        let _ = req.reply.send(json!({
                            "ok": false,
                            "error": "walk_to requires npc or numeric x and z",
                        }));
                        continue;
                    };
                    let Some(tz) = req.payload.get("z").and_then(Value::as_f64) else {
                        let _ = req.reply.send(json!({
                            "ok": false,
                            "error": "walk_to requires npc or numeric x and z",
                        }));
                        continue;
                    };
                    let ty = req
                        .payload
                        .get("y")
                        .and_then(Value::as_f64)
                        .map_or(feet.y, |v| v as f32);
                    Vec3::new(tx as f32, ty, tz as f32)
                };
                let tolerance = req
                    .payload
                    .get("tolerance")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.8)
                    .max(0.25) as f32;
                let timeout_ms = req
                    .payload
                    .get("timeout_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(15_000)
                    .min(28_000);
                let direct = req
                    .payload
                    .get("direct")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let sprint = req.payload.get("sprint").and_then(Value::as_bool);
                let walk_flag = req.payload.get("walk").and_then(Value::as_bool);
                let waypoints = if !direct && !walk.collision.is_empty() {
                    match walk.collision.find_path(
                        &walk.body,
                        viewer::bevy_to_area(feet),
                        viewer::bevy_to_area(goal),
                        6_000,
                    ) {
                        Some(pts) if !pts.is_empty() => {
                            pts.into_iter().map(viewer::area_to_bevy).collect()
                        }
                        _ => {
                            let _ = req.reply.send(json!({
                                "ok": false,
                                "error": "no walkable path found",
                                "from": [feet.x, feet.y, feet.z],
                                "to": [goal.x, goal.y, goal.z],
                            }));
                            continue;
                        }
                    }
                } else {
                    vec![goal]
                };
                bridge.active = Some(ActiveTask::WalkTo {
                    waypoints,
                    index: 0,
                    tolerance,
                    sprint,
                    walk: walk_flag,
                    deadline: Instant::now() + Duration::from_millis(timeout_ms),
                    reply: req.reply,
                });
            }
            "ui_state" => {
                let rows: Vec<Value> = (0..input::options::ROWS.len())
                    .map(|i| {
                        let (label, value) = game.menu.row_text(i, &game.mapper.profiles);
                        json!({ "index": i, "label": label, "value": value })
                    })
                    .collect();
                let picker = picker_res.as_deref().map(|p| {
                    json!({
                        "open": true,
                        "selected": p.selected,
                        "top": p.top,
                        "count": p.rows.len(),
                    })
                });
                #[cfg(feature = "flash_hud")]
                let flash_info = overlay.as_deref().map(|o| {
                    let st = o.thread.status();
                    json!({
                        "enabled": game.flash_hud,
                        "shown": o.shown,
                        "size": [o.size.0, o.size.1],
                        "prefs_open": o.prefs_open,
                        "ready": st.ready,
                        "failed": st.failed,
                    })
                });
                #[cfg(not(feature = "flash_hud"))]
                let flash_info: Option<Value> = None;
                let _ = req.reply.send(json!({
                    "ok": true,
                    "menu": {
                        "open": game.menu.open,
                        "cursor": game.menu.cursor,
                        "rows": rows,
                    },
                    "picker": picker,
                    "flash_hud": flash_info,
                    "creating": game.creating,
                    "talk_open": game.talk.is_some(),
                }));
            }
            "ui_inspect" => {
                #[cfg(feature = "flash_hud")]
                {
                    let Some(o) = overlay.as_deref_mut() else {
                        let _ = req.reply.send(json!({
                            "ok": false,
                            "error": "flash_hud overlay is not active",
                        }));
                        continue;
                    };
                    let filter = req
                        .payload
                        .get("filter")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let elements: Vec<Value> = o
                        .thread
                        .inspect_ui(filter)
                        .into_iter()
                        .map(|el| {
                            json!({
                                "path": el.path,
                                "name": el.name,
                                "kind": el.kind,
                                "text": el.text,
                                "clickable": el.clickable,
                                "x": el.x,
                                "y": el.y,
                                "width": el.width,
                                "height": el.height,
                                "center": [el.x + el.width * 0.5, el.y + el.height * 0.5],
                            })
                        })
                        .collect();
                    let _ = req.reply.send(json!({
                        "ok": true,
                        "count": elements.len(),
                        "elements": elements,
                    }));
                }
                #[cfg(not(feature = "flash_hud"))]
                {
                    let _ = req.reply.send(json!({
                        "ok": false,
                        "error": "flash_hud feature is not enabled",
                    }));
                }
            }
            "ui_click" => {
                #[cfg(feature = "flash_hud")]
                {
                    let Some(o) = overlay.as_deref_mut() else {
                        let _ = req.reply.send(json!({
                            "ok": false,
                            "error": "flash_hud overlay is not active",
                        }));
                        continue;
                    };
                    let right = req
                        .payload
                        .get("right")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let coords = if let Some(name) = req.payload.get("name").and_then(Value::as_str)
                    {
                        let found = o.thread.inspect_ui(Some(name.to_string()));
                        let picked = found.iter().find(|e| e.clickable).or_else(|| found.first());
                        picked.map(|e| {
                            (
                                e.x + e.width * 0.5,
                                e.y + e.height * 0.5,
                                Some(e.path.clone()),
                            )
                        })
                    } else if let (Some(x), Some(y)) = (
                        req.payload.get("x").and_then(Value::as_f64),
                        req.payload.get("y").and_then(Value::as_f64),
                    ) {
                        Some((x, y, None))
                    } else {
                        None
                    };
                    let Some((x, y, matched)) = coords else {
                        let _ = req.reply.send(json!({
                            "ok": false,
                            "error": "ui_click requires numeric x/y or matching element name",
                        }));
                        continue;
                    };
                    o.synthetic_mouse_until = Some(Instant::now() + Duration::from_millis(500));
                    o.thread.mouse(flash_hud::Mouse::Move { x, y });
                    o.thread.mouse(flash_hud::Mouse::Down { x, y, right });
                    o.thread.mouse(flash_hud::Mouse::Up { x, y, right });
                    let _ = req.reply.send(json!({
                        "ok": true,
                        "x": x,
                        "y": y,
                        "right": right,
                        "matched": matched,
                    }));
                }
                #[cfg(not(feature = "flash_hud"))]
                {
                    let _ = req.reply.send(json!({
                        "ok": false,
                        "error": "flash_hud feature is not enabled",
                    }));
                }
            }
            "ui_hover" => {
                #[cfg(feature = "flash_hud")]
                {
                    let Some(o) = overlay.as_deref_mut() else {
                        let _ = req.reply.send(json!({
                            "ok": false,
                            "error": "flash_hud overlay is not active",
                        }));
                        continue;
                    };
                    let coords = if let Some(name) = req.payload.get("name").and_then(Value::as_str)
                    {
                        let found = o.thread.inspect_ui(Some(name.to_string()));
                        let picked = found.iter().find(|e| e.clickable).or_else(|| found.first());
                        picked.map(|e| {
                            (
                                e.x + e.width * 0.5,
                                e.y + e.height * 0.5,
                                Some(e.path.clone()),
                            )
                        })
                    } else if let (Some(x), Some(y)) = (
                        req.payload.get("x").and_then(Value::as_f64),
                        req.payload.get("y").and_then(Value::as_f64),
                    ) {
                        Some((x, y, None))
                    } else {
                        None
                    };
                    let Some((x, y, matched)) = coords else {
                        let _ = req.reply.send(json!({
                            "ok": false,
                            "error": "ui_hover requires numeric x/y or matching element name",
                        }));
                        continue;
                    };
                    o.synthetic_mouse_until = Some(Instant::now() + Duration::from_millis(500));
                    o.thread.mouse(flash_hud::Mouse::Move { x, y });
                    let _ = req.reply.send(json!({
                        "ok": true,
                        "x": x,
                        "y": y,
                        "matched": matched,
                    }));
                }
                #[cfg(not(feature = "flash_hud"))]
                {
                    let _ = req.reply.send(json!({
                        "ok": false,
                        "error": "flash_hud feature is not enabled",
                    }));
                }
            }
            "ui_drag" => {
                #[cfg(feature = "flash_hud")]
                {
                    if overlay.is_none() {
                        let _ = req.reply.send(json!({
                            "ok": false,
                            "error": "flash_hud overlay is not active",
                        }));
                        continue;
                    }
                    let Some(from_x) = req.payload.get("from_x").and_then(Value::as_f64) else {
                        let _ = req.reply.send(json!({
                            "ok": false,
                            "error": "ui_drag requires numeric from_x/from_y and to_x/to_y",
                        }));
                        continue;
                    };
                    let Some(from_y) = req.payload.get("from_y").and_then(Value::as_f64) else {
                        let _ = req.reply.send(json!({
                            "ok": false,
                            "error": "ui_drag requires numeric from_x/from_y and to_x/to_y",
                        }));
                        continue;
                    };
                    let to_x = req.payload.get("to_x").and_then(Value::as_f64).or_else(|| {
                        req.payload
                            .get("dx")
                            .and_then(Value::as_f64)
                            .map(|dx| from_x + dx)
                    });
                    let to_y = req.payload.get("to_y").and_then(Value::as_f64).or_else(|| {
                        req.payload
                            .get("dy")
                            .and_then(Value::as_f64)
                            .map(|dy| from_y + dy)
                    });
                    let (Some(to_x), Some(to_y)) = (to_x, to_y) else {
                        let _ = req.reply.send(json!({
                            "ok": false,
                            "error": "ui_drag requires to_x/to_y or dx/dy",
                        }));
                        continue;
                    };
                    let steps = req
                        .payload
                        .get("steps")
                        .and_then(Value::as_u64)
                        .unwrap_or(8)
                        .clamp(2, 60) as u32;
                    bridge.active = Some(ActiveTask::UiDrag {
                        from_x,
                        from_y,
                        to_x,
                        to_y,
                        step: 0,
                        steps,
                        next_step: Instant::now(),
                        reply: req.reply,
                    });
                    break;
                }
                #[cfg(not(feature = "flash_hud"))]
                {
                    let _ = req.reply.send(json!({
                        "ok": false,
                        "error": "flash_hud feature is not enabled",
                    }));
                }
            }
            "pad_press" | "pad_down" | "pad_up" | "pad_stick" => {
                let pad = match bridge.pad {
                    Some(pad) => pad,
                    None => {
                        // It exists from the next frame on, when Bevy reads
                        // the events below.
                        let name = Name::new("OpenHero control bridge");
                        let pad = commands.spawn((name, Gamepad::default())).id();
                        bridge.pad = Some(pad);
                        pad
                    }
                };
                match parse_pad_order(cmd, &req.payload, pad) {
                    Ok(order) => {
                        pads.raw.write_batch(order.now);
                        bridge.active = Some(ActiveTask::Pad {
                            until: Instant::now() + order.hold,
                            after: order.after,
                            settle: PAD_SETTLE_FRAMES,
                            answer: json!({ "ok": true }),
                            reply: req.reply,
                        });
                    }
                    Err(error) => {
                        let _ = req.reply.send(json!({ "ok": false, "error": error }));
                    }
                }
            }
            "menu_focus" => {
                let state = menu_focus_json(&pads.focus, &pads.windows, &pads.targets);
                let _ = req.reply.send(state);
            }
            "ui_panel" => {
                #[cfg(feature = "flash_hud")]
                {
                    let Some(o) = overlay.as_deref_mut() else {
                        let _ = req.reply.send(json!({
                            "ok": false,
                            "error": "flash_hud overlay is not active",
                        }));
                        continue;
                    };
                    let panel = req
                        .payload
                        .get("panel")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    let open = req
                        .payload
                        .get("open")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let ok = match panel.as_str() {
                        "preferences" | "prefs" => {
                            crate::flash::preferences_ui::set_open(o, &mut game, open);
                            true
                        }
                        "addons" | "openhero_addons" | "mod_manager" => {
                            if open {
                                crate::flash::preferences_ui::open_addons(o, &mut game);
                            } else {
                                crate::flash::preferences_ui::close(o, &mut game);
                            }
                            true
                        }
                        "character" | "character_sheet" => {
                            crate::flash::set_character_sheet_open(o, open);
                            true
                        }
                        "inventory" | "bags" => {
                            crate::flash::set_inventory_open(o, open);
                            true
                        }
                        "missions" | "mission_log" => {
                            o.thread.invoke(
                                "onChangedMissionLogEnabled",
                                vec![flash_hud::Value::Bool(open)],
                            );
                            true
                        }
                        "map" | "world_map" => {
                            o.thread
                                .invoke("showWorldMap", vec![flash_hud::Value::Bool(open)]);
                            true
                        }
                        "abilities" | "ability_page" => {
                            crate::flash::set_abilities_open(o, open);
                            true
                        }
                        "layout" | "layout_editor" => {
                            o.thread.invoke(
                                "asInvokeOnToggleEditMode",
                                vec![flash_hud::Value::Bool(open)],
                            );
                            true
                        }
                        _ => false,
                    };
                    if ok {
                        if open {
                            o.schedule_panel_sync();
                        }
                        let _ = req
                            .reply
                            .send(json!({ "ok": true, "panel": panel, "open": open }));
                    } else {
                        let _ = req.reply.send(json!({
                            "ok": false,
                            "error": format!("unknown panel '{panel}'"),
                        }));
                    }
                }
                #[cfg(not(feature = "flash_hud"))]
                {
                    let _ = req.reply.send(json!({
                        "ok": false,
                        "error": "flash_hud feature is not enabled",
                    }));
                }
            }
            "ui_menu" => {
                let action = req
                    .payload
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("toggle")
                    .trim()
                    .to_ascii_lowercase();
                let g = &mut *game;
                let mut ok = true;
                match action.as_str() {
                    "open" => g.menu.open = true,
                    "close" => g.menu.open = false,
                    "toggle" => g.menu.toggle(),
                    "up" => {
                        g.menu.nav(viewer::options::Nav::Up, &mut g.mapper.profiles);
                    }
                    "down" => {
                        g.menu
                            .nav(viewer::options::Nav::Down, &mut g.mapper.profiles);
                    }
                    "left" => {
                        g.menu
                            .nav(viewer::options::Nav::Left, &mut g.mapper.profiles);
                    }
                    "right" => {
                        g.menu
                            .nav(viewer::options::Nav::Right, &mut g.mapper.profiles);
                    }
                    "enter" | "activate" | "select" => {
                        g.menu
                            .nav(viewer::options::Nav::Select, &mut g.mapper.profiles);
                    }
                    "back" => {
                        g.menu
                            .nav(viewer::options::Nav::Back, &mut g.mapper.profiles);
                    }
                    _ => ok = false,
                }
                let _ = req.reply.send(json!({
                    "ok": ok,
                    "open": g.menu.open,
                    "cursor": g.menu.cursor,
                }));
            }
            "press" => {
                let name = req
                    .payload
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let slot = req
                    .payload
                    .get("slot")
                    .and_then(Value::as_u64)
                    .and_then(|v| u8::try_from(v).ok());
                if let Some(action) = parse_action(name, slot) {
                    act(
                        &mut game,
                        &Frame {
                            pressed: vec![action],
                            ..default()
                        },
                    );
                    if opens_window(action) {
                        game.frame.pressed.push(action);
                    }
                    let _ = req.reply.send(json!({ "ok": true }));
                } else {
                    let _ = req.reply.send(json!({
                        "ok": false,
                        "error": format!("unknown action '{name}'"),
                    }));
                }
            }
            "talk_choose" => {
                let choice = req
                    .payload
                    .get("choice")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                let Some(t) = game.talk.as_mut() else {
                    let _ = req
                        .reply
                        .send(json!({ "ok": false, "error": "no active conversation" }));
                    continue;
                };
                if choice == 0 || !t.wheel_visible() {
                    let _ = req.reply.send(json!({
                        "ok": false,
                        "error": "dialog wheel is not visible or choice index is invalid (1-based)",
                    }));
                    continue;
                }
                let picked = t.walk.pick_for(&t.class, t.female, choice - 1);
                if picked {
                    t.walk.skip_silent_routing(&t.class, t.female);
                    t.selected = 0;
                    let _ = req.reply.send(json!({ "ok": true, "choice": choice }));
                } else {
                    let _ = req.reply.send(json!({
                        "ok": false,
                        "error": format!("choice {choice} out of range"),
                    }));
                }
            }
            "talk_skip" => {
                let Some(t) = game.talk.as_mut() else {
                    let _ = req
                        .reply
                        .send(json!({ "ok": false, "error": "no active conversation" }));
                    continue;
                };
                if !t.walk.ended() {
                    if t.walk.is_choice_for(&t.class, t.female) {
                        if let Some(director) = t.director.as_mut() {
                            let _ = director.skip_to_end();
                        }
                        t.stop_voice = true;
                    } else {
                        t.walk.pick_for(&t.class, t.female, 0);
                        t.walk.skip_silent_routing(&t.class, t.female);
                        t.selected = 0;
                    }
                }
                let _ = req
                    .reply
                    .send(json!({ "ok": true, "ended": t.walk.ended() }));
            }
            // As Escape does, so what the conversation changed is undone.
            "talk_close" => {
                game.close_talk(true);
                let _ = req.reply.send(json!({ "ok": true }));
            }
            "wait" => {
                let until_name = req
                    .payload
                    .get("until")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let Some(until) = WaitCondition::parse(until_name) else {
                    let _ = req.reply.send(json!({
                        "ok": false,
                        "error": format!("unknown wait condition '{until_name}'"),
                    }));
                    continue;
                };
                let timeout_ms = req
                    .payload
                    .get("timeout_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(10_000)
                    .min(25_000);
                if check_wait_condition(until, &game, loading) {
                    let _ = req
                        .reply
                        .send(json!({ "ok": true, "matched": true, "elapsed_ms": 0 }));
                } else {
                    let now = Instant::now();
                    bridge.active = Some(ActiveTask::Wait {
                        until,
                        started: now,
                        deadline: now + Duration::from_millis(timeout_ms),
                        reply: req.reply,
                    });
                }
            }
            "screenshot" => {
                let Some(path_str) = req.payload.get("path").and_then(Value::as_str) else {
                    let _ = req
                        .reply
                        .send(json!({ "ok": false, "error": "screenshot requires string path" }));
                    continue;
                };
                let path = PathBuf::from(path_str);
                if let Some(parent) = path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    let _ = std::fs::create_dir_all(parent);
                }
                if Path::new(&path).exists() {
                    let _ = std::fs::remove_file(&path);
                }
                commands
                    .spawn(Screenshot::primary_window())
                    .observe(save_to_disk(path.clone()));
                bridge.active = Some(ActiveTask::Screenshot {
                    path,
                    deadline: Instant::now() + Duration::from_secs(5),
                    reply: req.reply,
                });
            }
            "lamp_snapshot" => {
                let Some(folder) = req.payload.get("folder").and_then(Value::as_str) else {
                    let _ = req.reply.send(
                        json!({ "ok": false, "error": "lamp_snapshot requires string folder" }),
                    );
                    continue;
                };
                commands.insert_resource(crate::lamp_snapshot::LampSnapshotRequest(folder.into()));
                let _ = req.reply.send(json!({ "ok": true, "folder": folder }));
            }
            "spawn_enemy" => {
                let query = req
                    .payload
                    .get("record")
                    .or_else(|| req.payload.get("query"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let picked = if !query.is_empty() && query.starts_with("npc.") {
                    Some(query.to_string())
                } else if let Some(list) = enemy_list.as_deref() {
                    if query.is_empty() {
                        list.records.first().cloned()
                    } else {
                        let q = query.to_ascii_lowercase();
                        list.records
                            .iter()
                            .find(|r| r.to_ascii_lowercase().contains(&q))
                            .cloned()
                    }
                } else {
                    None
                };
                if let Some(record) = picked {
                    commands.insert_resource(spawner::SpawnRequest(record.clone()));
                    let _ = req.reply.send(json!({ "ok": true, "record": record }));
                } else {
                    let _ = req.reply.send(json!({
                        "ok": false,
                        "error": format!("no matching enemy record for '{query}'"),
                    }));
                }
            }
            "fx_state" => {
                let instances: Vec<Value> = fx_inspect
                    .instances
                    .iter()
                    .map(|inst| {
                        json!({
                            "name": inst.spec_name(),
                            "age": inst.age(),
                            "max_age": inst.max_age(),
                            "caster": inst.caster_id().0,
                            "target": inst.target_id().map(|t| t.0),
                            "nodes": inst.node_count(),
                            "movers": inst.mover_count(),
                            "stopping": inst.stopping(),
                            "owned": inst.owned_count(),
                        })
                    })
                    .collect();
                let _ = req.reply.send(json!({
                    "ok": true,
                    "counts": {
                        "instances": instances.len(),
                        "particle_systems": fx_inspect.particle_systems.iter().count(),
                        "particles": fx_inspect.particle_systems.iter().map(|p| p.particle_count()).sum::<usize>(),
                        "particle_trails": fx_inspect.particle_systems.iter().map(|p| p.trail_count()).sum::<usize>(),
                        "batched_blaster_bolts": fx_inspect.blasters.active_count(),
                        "batched_models": 0,
                        "tracked_projectiles": fx_inspect.oracle.active_count(),
                        "timed_meshes": fx_inspect.meshes.iter().count(),
                        "lights": fx_inspect.lights.iter().count(),
                        "beams": fx_inspect.beams.iter().count(),
                    },
                    "budget": {
                        "tier": fx_inspect.budget.tier,
                        "limit": fx_inspect.budget.effective_limit(),
                        "threshold": fx_inspect.budget.threshold,
                        "culled_this_frame": fx_inspect.budget.culled_this_frame,
                    },
                    "accum_trails": {
                        "enabled": fx_inspect.accum_trails.enabled,
                        "decay_rate": fx_inspect.accum_trails.decay_rate,
                    },
                    "instances": instances,
                }));
            }
            "set_class" => {
                let class_q = req
                    .payload
                    .get("class")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                let disc_q = req
                    .payload
                    .get("discipline")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase());
                let found =
                    input::options::LOADOUTS
                        .iter()
                        .enumerate()
                        .find(|(_, (key, label))| {
                            key.eq_ignore_ascii_case(&class_q)
                                || label.to_ascii_lowercase().contains(&class_q)
                        });
                if let Some((idx, (key, label))) = found {
                    game.menu.gameplay.loadout = idx;
                    let discs = input::options::disciplines_of(key);
                    let disc_idx = disc_q
                        .as_deref()
                        .and_then(|dq| {
                            discs.iter().position(|d| {
                                d.key.eq_ignore_ascii_case(dq)
                                    || d.name.to_ascii_lowercase().contains(dq)
                            })
                        })
                        .unwrap_or(0);
                    game.menu.gameplay.discipline = disc_idx;
                    commands.insert_resource(crate::LoadoutRequest);
                    let disc_name = discs.get(disc_idx).map(|d| d.key).unwrap_or("");
                    let _ = req.reply.send(json!({
                        "ok": true,
                        "class": key,
                        "label": label,
                        "discipline": disc_name,
                    }));
                } else {
                    let available: Vec<&str> =
                        input::options::LOADOUTS.iter().map(|(k, _)| *k).collect();
                    let _ = req.reply.send(json!({
                        "ok": false,
                        "error": format!("unknown class '{class_q}'"),
                        "available": available,
                    }));
                }
            }
            "reset_cooldowns" => {
                if let Some(p) = game.world.units.iter_mut().find(|u| u.id == viewer::PLAYER) {
                    p.caster.cooldowns.clear();
                    p.gcd_until = 0;
                    p.staggered_until = 0;
                    p.stunned_until = 0;
                    p.hp = p.max_hp;
                    p.resource.current = p.resource.max;
                    p.resource_debt = 0;
                }
                let _ = req.reply.send(json!({ "ok": true }));
            }
            "quit" => {
                let _ = req.reply.send(json!({ "ok": true }));
                exit.write(AppExit::Success);
                break;
            }
            other => {
                let _ = req.reply.send(json!({
                    "ok": false,
                    "error": format!("unknown cmd '{other}'"),
                }));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_named_and_slot_actions() {
        assert_eq!(parse_action("interact", None), Some(Action::Interact));
        assert_eq!(
            parse_action("target_nearest", None),
            Some(Action::TargetNearest)
        );
        assert_eq!(
            parse_action("slot_3", None),
            Some(Action::Slot { bar: 0, slot: 2 })
        );
        assert_eq!(
            parse_action("", Some(1)),
            Some(Action::Slot { bar: 0, slot: 0 })
        );
        for (name, action) in [
            ("swap_shoulder", Action::SwapShoulder),
            ("free_cursor", Action::FreeCursor),
            ("bash", Action::Bash),
            ("break_free", Action::BreakFree),
            ("take_cover", Action::TakeCover),
            ("bar_swap", Action::BarSwap),
            ("ability_group", Action::AbilityGroup),
            ("ability_wheel", Action::AbilityWheel),
            ("toggle_hud", Action::ToggleHud),
        ] {
            assert_eq!(parse_action(name, None), Some(action), "{name}");
            assert!(!opens_window(action), "{name}");
        }
        for (name, action) in [
            ("map", Action::Map),
            ("inventory", Action::Inventory),
            ("character_sheet", Action::CharacterSheet),
            ("abilities", Action::Abilities),
            ("mission_log", Action::MissionLog),
            ("companions", Action::Companions),
            ("mail", Action::Mail),
            ("codex", Action::Codex),
            ("collections", Action::Collections),
            ("crew_skills", Action::CrewSkills),
            ("preferences", Action::Preferences),
            ("window_ring", Action::WindowRing),
        ] {
            assert_eq!(parse_action(name, None), Some(action), "{name}");
            assert!(opens_window(action), "{name}");
        }
        assert_eq!(parse_action("", Some(13)), None);
        assert_eq!(parse_action("nonsense", None), None);
    }

    #[test]
    fn parses_wait_conditions() {
        assert_eq!(WaitCondition::parse("ready"), Some(WaitCondition::Ready));
        assert_eq!(
            WaitCondition::parse("talk_wheel"),
            Some(WaitCondition::TalkWheel)
        );
        assert_eq!(
            WaitCondition::parse("out_of_combat"),
            Some(WaitCondition::OutOfCombat)
        );
        assert_eq!(WaitCondition::parse("nope"), None);
    }

    fn button(pad: Entity, button: GamepadButton, value: f32) -> RawGamepadEvent {
        RawGamepadEvent::Button(RawGamepadButtonChangedEvent::new(pad, button, value))
    }

    fn axis(pad: Entity, axis: GamepadAxis, value: f32) -> RawGamepadEvent {
        RawGamepadEvent::Axis(RawGamepadAxisChangedEvent::new(pad, axis, value))
    }

    #[test]
    fn parses_every_button_of_a_gamepad() {
        for (names, button) in [
            (["a", "south"], GamepadButton::South),
            (["b", "east"], GamepadButton::East),
            (["x", "west"], GamepadButton::West),
            (["y", "north"], GamepadButton::North),
            (["lb", "left_bumper"], GamepadButton::LeftTrigger),
            (["rb", "right_bumper"], GamepadButton::RightTrigger),
            (["lt", "left_trigger"], GamepadButton::LeftTrigger2),
            (["rt", "right_trigger"], GamepadButton::RightTrigger2),
            (["select", "view"], GamepadButton::Select),
            (["start", "menu"], GamepadButton::Start),
            (["ls", "left_stick"], GamepadButton::LeftThumb),
            (["rs", "Right-Stick"], GamepadButton::RightThumb),
            (["up", "dpad_up"], GamepadButton::DPadUp),
            (["down", "dpad_down"], GamepadButton::DPadDown),
            (["left", "dpad_left"], GamepadButton::DPadLeft),
            (["right", "DPad-Right"], GamepadButton::DPadRight),
        ] {
            for name in names {
                assert_eq!(parse_pad_button(name), Some(button), "{name}");
            }
        }
        assert_eq!(parse_pad_button("home"), None);
    }

    #[test]
    fn parses_gamepad_commands() {
        let pad = Entity::PLACEHOLDER;
        let south = |value| vec![button(pad, GamepadButton::South, value)];
        let order = |cmd, payload| parse_pad_order(cmd, &payload, pad);
        let press = order("pad_press", json!({ "button": "a", "hold_ms": 400 })).unwrap();
        assert_eq!((press.now, press.after), (south(1.0), south(0.0)));
        assert_eq!(press.hold, Duration::from_millis(400));
        // A tap has no time, and a very long press is cut short.
        let tap = order("pad_press", json!({ "button": "a" })).unwrap();
        assert_eq!((tap.after, tap.hold), (south(0.0), Duration::ZERO));
        let long = order("pad_press", json!({ "button": "a", "hold_ms": 9_000_000 })).unwrap();
        assert_eq!(long.hold, Duration::from_millis(PAD_HOLD_LIMIT));
        // These two do one thing each.
        let down = order("pad_down", json!({ "button": "a" })).unwrap();
        assert_eq!((down.now, down.after), (south(1.0), Vec::new()));
        let up = order("pad_up", json!({ "button": "a" })).unwrap();
        assert_eq!((up.now, up.after), (south(0.0), Vec::new()));

        let right = |x, y| {
            vec![
                axis(pad, GamepadAxis::RightStickX, x),
                axis(pad, GamepadAxis::RightStickY, y),
            ]
        };
        let tilt = json!({ "stick": "right", "x": 0.5, "y": -7.0 });
        let stays = order("pad_stick", tilt).unwrap();
        assert_eq!((stays.now, stays.after), (right(0.5, -1.0), Vec::new()));
        let tilt = json!({ "stick": "right", "x": 0.0, "y": 1.0, "hold_ms": 100 });
        let back = order("pad_stick", tilt).unwrap();
        assert_eq!((back.now, back.after), (right(0.0, 1.0), right(0.0, 0.0)));

        for (cmd, payload) in [
            ("pad_press", json!({})),
            ("pad_press", json!({ "button": "home" })),
            ("pad_press", json!({ "button": "a", "hold_ms": -1 })),
            ("pad_stick", json!({ "x": 0.0, "y": 1.0 })),
            ("pad_stick", json!({ "stick": "left", "x": 0.0 })),
        ] {
            assert!(order(cmd, payload.clone()).is_err(), "{cmd} {payload}");
        }
    }

    /// Bevy's own systems turn the commands into buttons and sticks, without a
    /// real gamepad.
    #[test]
    fn bevy_reads_the_made_up_gamepad() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::input::InputPlugin));
        let pad = app.world_mut().spawn(Gamepad::default()).id();
        let mut send = |events: Vec<RawGamepadEvent>| {
            app.world_mut().write_message_batch(events);
            app.update();
            let state = app.world().entity(pad).get::<Gamepad>().unwrap();
            (
                state.just_pressed(GamepadButton::South),
                state.pressed(GamepadButton::South),
                state.just_released(GamepadButton::South),
                state.left_stick(),
            )
        };
        let order = |cmd, payload| parse_pad_order(cmd, &payload, pad).unwrap();
        let press = order("pad_press", json!({ "button": "a", "hold_ms": 100 }));
        assert_eq!(send(press.now), (true, true, false, Vec2::ZERO));
        assert_eq!(send(Vec::new()), (false, true, false, Vec2::ZERO));
        assert_eq!(send(press.after), (false, false, true, Vec2::ZERO));
        let tilt = json!({ "stick": "left", "x": 0.0, "y": 1.0, "hold_ms": 100 });
        let tilt = order("pad_stick", tilt);
        assert_eq!(send(tilt.now), (false, false, false, Vec2::Y));
        assert_eq!(send(tilt.after), (false, false, false, Vec2::ZERO));
    }

    #[test]
    fn the_menu_focus_is_given_as_json() {
        use crate::menu_focus::{Actions, Layer, Marks, TargetId, TargetKey};
        let state = menu_focus_json(
            &MenuFocus::default(),
            &MenuWindows::default(),
            &MenuTargets::default(),
        );
        assert_eq!(state["ok"], true);
        assert_eq!(state["device"], "mouse");
        assert_eq!(state["has_pad"], false);
        assert_eq!(state["focus"]["target"], Value::Null);
        assert_eq!(state["top"], Value::Null);
        assert_eq!(state["windows"], json!([]));
        assert_eq!(state["targets"], json!([]));

        let rect = Rect::new(10.0, 40.0, 110.0, 70.0);
        let window = window_json(
            &OpenWindow::new("bag")
                .layer(Layer::Question)
                .rect(Some(rect)),
        );
        assert_eq!(window["id"], "bag");
        assert_eq!(window["layer"], "question");
        assert_eq!(window["modal"], true);
        assert_eq!(window["rect"]["center"], json!([60.0, 55.0]));

        let target = target_json(&LiveTarget {
            key: TargetKey {
                window: "bag".into(),
                id: TargetId::of("slots", 3),
            },
            list: Some("slots".into()),
            rect,
            clip: None,
            actions: Actions {
                click: Some("Choose".into()),
                drag: true,
                ..default()
            },
            marks: Marks::default(),
            aim: Vec2::splat(0.5),
            entity: None,
            interacts: false,
        });
        assert_eq!(target["id"], "slots/3");
        assert_eq!(target["list"], "slots");
        assert_eq!(target["click"], "Choose");
        assert_eq!(target["second"], Value::Null);
        assert_eq!(target["drag"], true);
        assert_eq!(target["shown"], true);
        assert_eq!(target["rect"]["width"], 100.0);
    }

    #[test]
    fn unix_socket_round_trip_handles_requests() {
        let sock =
            std::env::temp_dir().join(format!("openhero-control-test-{}.sock", std::process::id()));
        let bridge = ControlBridge::bind(sock.clone()).expect("bind socket");
        let client_sock = sock.clone();
        let client = std::thread::spawn(move || {
            let mut stream = UnixStream::connect(&client_sock).expect("connect");
            writeln!(stream, r#"{{"cmd":"ping"}}"#).expect("write");
            stream.flush().expect("flush");
            let mut line = String::new();
            BufReader::new(stream).read_line(&mut line).expect("read");
            line
        });

        let req = bridge
            .rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(2))
            .expect("receive request");
        assert_eq!(req.payload["cmd"], "ping");
        req.reply.send(json!({ "ok": true, "pong": true })).unwrap();

        let reply_line = client.join().expect("join client");
        let parsed: Value = serde_json::from_str(reply_line.trim()).expect("parse reply");
        assert_eq!(parsed["ok"], true);
        assert_eq!(parsed["pong"], true);
        drop(bridge);
        assert!(!sock.exists());
    }
}
