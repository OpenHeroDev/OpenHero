//! The small scripts on the frames of the movies' timelines.
//!
//! They stop, play and move timelines, and one kind sets a few properties of a
//! named clip to random numbers. [`compile`] turns their bytecode into a list
//! of [`Op`]s with the texts already looked up.

use std::sync::Arc;

use swf::avm1::read::Reader;
use swf::avm1::types::{Action, Value};

/// A constant in a script.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Constant {
    Undefined,
    Bool(bool),
    Number(f64),
    Text(Arc<str>),
}

/// One step of a script. Each takes its values from the top of a stack and
/// puts its result there.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Op {
    Push(Constant),
    Pop,
    GetVariable,
    SetVariable,
    GetMember,
    SetMember,
    Random,
    Add,
    Subtract,
    Multiply,
    CallFunction,
    CallMethod,
    Stop,
    Play,
    NextFrame,
    PreviousFrame,
    /// Go to a frame, counted from 0, and stop there.
    GotoFrame(u16),
    /// Go to a label and stop there.
    GotoLabel(Arc<str>),
    /// Go to the frame on the stack, which is a number from 1 or a label. Then
    /// play or stop.
    GotoValue {
        play: bool,
        offset: u16,
    },
}

type Text<'a> = &'a dyn Fn(&swf::SwfStr) -> String;

fn constant(value: &Value<'_>, pool: &[Arc<str>], text: Text<'_>) -> Option<Constant> {
    Some(match value {
        Value::Undefined | Value::Null => Constant::Undefined,
        Value::Bool(value) => Constant::Bool(*value),
        Value::Int(value) => Constant::Number(f64::from(*value)),
        Value::Float(value) => Constant::Number(f64::from(*value)),
        Value::Double(value) => Constant::Number(*value),
        Value::Str(value) => Constant::Text(text(value).into()),
        Value::ConstantPool(at) => Constant::Text(pool.get(usize::from(*at))?.clone()),
        Value::Register(_) | Value::Invalid { .. } => return None,
    })
}

/// Turn bytecode into steps. The second list names every step that is left
/// out.
pub(super) fn compile(code: &[u8], text: Text<'_>) -> (Vec<Op>, Vec<String>) {
    let mut ops = Vec::new();
    let mut notes = Vec::new();
    let mut pool: Vec<Arc<str>> = Vec::new();
    let mut reader = Reader::new(code);
    while !reader.get_ref().is_empty() {
        let action = match reader.read_action() {
            Ok(action) => action,
            Err(error) => {
                notes.push(format!("a damaged script: {error}"));
                break;
            }
        };
        let op = match action {
            Action::End => break,
            Action::ConstantPool(read) => {
                pool = read.strings.iter().map(|s| text(s).into()).collect();
                continue;
            }
            Action::Push(values) => {
                for value in values {
                    let known = value.ok().and_then(|v| constant(&v, &pool, text));
                    if known.is_none() {
                        notes.push("a script uses a value of another kind".into());
                    }
                    ops.push(Op::Push(known.unwrap_or(Constant::Undefined)));
                }
                continue;
            }
            Action::Pop => Op::Pop,
            Action::GetVariable => Op::GetVariable,
            Action::SetVariable => Op::SetVariable,
            Action::GetMember => Op::GetMember,
            Action::SetMember => Op::SetMember,
            Action::RandomNumber => Op::Random,
            Action::Add | Action::Add2 => Op::Add,
            Action::Subtract => Op::Subtract,
            Action::Multiply => Op::Multiply,
            Action::CallFunction => Op::CallFunction,
            Action::CallMethod => Op::CallMethod,
            Action::Stop => Op::Stop,
            Action::Play => Op::Play,
            Action::NextFrame => Op::NextFrame,
            Action::PreviousFrame => Op::PreviousFrame,
            Action::GotoFrame(goto) => Op::GotoFrame(goto.frame),
            Action::GotoLabel(goto) => Op::GotoLabel(text(goto.label).into()),
            Action::GotoFrame2(goto) => Op::GotoValue {
                play: goto.set_playing,
                offset: goto.scene_offset,
            },
            other => {
                let other = format!("{other:?}");
                let name = other.split(['(', ' ', '{']).next().unwrap_or_default();
                notes.push(format!("a script step {name}, skipped"));
                continue;
            }
        };
        ops.push(op);
    }
    (ops, notes)
}

/// The frame that an icon clip goes to when it is made. Its `construct` event
/// writes the frame's label into `image`, and `gotoAndStop` into `path`.
pub(super) fn start_frame(code: &[u8], text: Text<'_>) -> Option<Arc<str>> {
    let mut pool: Vec<Arc<str>> = Vec::new();
    let mut stack: Vec<Constant> = Vec::new();
    let mut image = None;
    let mut path: Option<Arc<str>> = None;
    let mut reader = Reader::new(code);
    while !reader.get_ref().is_empty() {
        match reader.read_action().ok()? {
            Action::End => break,
            Action::ConstantPool(read) => {
                pool = read.strings.iter().map(|s| text(s).into()).collect();
            }
            Action::Push(values) => {
                for value in values {
                    let known = value.ok().and_then(|v| constant(&v, &pool, text));
                    stack.push(known.unwrap_or(Constant::Undefined));
                }
            }
            Action::SetVariable => {
                let value = stack.pop();
                if let (Some(Constant::Text(value)), Some(Constant::Text(name))) =
                    (value, stack.pop())
                {
                    match &*name {
                        "image" => image = Some(value),
                        "path" => path = Some(value),
                        _ => {}
                    }
                }
            }
            // Other components set lists and objects, and none of them is an
            // icon.
            _ => break,
        }
    }
    let goes = path.is_none_or(|path| &*path == "gotoAndStop");
    image.filter(|image| goes && !image.is_empty())
}
