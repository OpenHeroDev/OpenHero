//! Runs the small scripts on the timelines' frames.

use std::sync::Arc;

use bevy::math::Vec2;

use super::super::movie::log_once;
use super::super::movie::script::{Constant, Op};
use super::Shared;
use super::world::{Kind, World};

/// A value while a script runs.
#[derive(Debug, Clone, PartialEq)]
enum Value {
    Undefined,
    Bool(bool),
    Number(f64),
    Text(Arc<str>),
    /// A clip, with its generation.
    Clip(usize, u32),
}

impl Value {
    fn number(&self) -> f64 {
        match self {
            Value::Number(value) => *value,
            Value::Bool(value) => f64::from(u8::from(*value)),
            Value::Text(text) => text.trim().parse().unwrap_or(f64::NAN),
            Value::Undefined | Value::Clip(..) => f64::NAN,
        }
    }

    fn text(&self) -> Arc<str> {
        match self {
            Value::Text(text) => text.clone(),
            Value::Number(value) => value.to_string().into(),
            Value::Bool(value) => value.to_string().into(),
            Value::Undefined | Value::Clip(..) => "".into(),
        }
    }
}

impl From<&Constant> for Value {
    fn from(constant: &Constant) -> Self {
        match constant {
            Constant::Undefined => Value::Undefined,
            Constant::Bool(value) => Value::Bool(*value),
            Constant::Number(value) => Value::Number(*value),
            Constant::Text(text) => Value::Text(text.clone()),
        }
    }
}

/// The values of a running script. Taking from an empty stack gives nothing,
/// as in Flash.
#[derive(Default)]
struct Stack(Vec<Value>);

impl Stack {
    fn pop(&mut self) -> Value {
        self.0.pop().unwrap_or(Value::Undefined)
    }

    fn push(&mut self, value: Value) {
        self.0.push(value);
    }
}

fn add(left: &Value, right: &Value) -> Value {
    if matches!(left, Value::Text(_)) || matches!(right, Value::Text(_)) {
        return Value::Text(format!("{}{}", left.text(), right.text()).into());
    }
    Value::Number(left.number() + right.number())
}

impl World {
    /// Run one script on a clip.
    pub(super) fn run(&mut self, shared: &Shared, clip: usize, ops: &[Op]) {
        let generation = self.clips[clip].generation;
        let mut stack = Stack::default();
        for op in ops {
            // A script can take its own clip away.
            if self.clips[clip].generation != generation {
                return;
            }
            match op {
                Op::Push(constant) => stack.push(constant.into()),
                Op::Pop => {
                    stack.pop();
                }
                Op::GetVariable => {
                    let name = stack.pop().text();
                    let value = match &*name {
                        "this" => Value::Clip(clip, generation),
                        name => self.member(shared, clip, name),
                    };
                    stack.push(value);
                }
                Op::SetVariable => {
                    let value = stack.pop();
                    let name = stack.pop().text();
                    self.set_member(shared, clip, &name, &value);
                }
                Op::GetMember => {
                    let name = stack.pop().text();
                    let value = match self.clip_of(&stack.pop()) {
                        Some(object) => self.member(shared, object, &name),
                        None => Value::Undefined,
                    };
                    stack.push(value);
                }
                Op::SetMember => {
                    let value = stack.pop();
                    let name = stack.pop().text();
                    if let Some(object) = self.clip_of(&stack.pop()) {
                        self.set_member(shared, object, &name, &value);
                    }
                }
                Op::Random => {
                    let below = stack.pop().number().max(0.0) as u32;
                    let value = self.random(below);
                    stack.push(Value::Number(f64::from(value)));
                }
                Op::Add => {
                    let (right, left) = (stack.pop(), stack.pop());
                    stack.push(add(&left, &right));
                }
                Op::Subtract => {
                    let (right, left) = (stack.pop(), stack.pop());
                    stack.push(Value::Number(left.number() - right.number()));
                }
                Op::Multiply => {
                    let (right, left) = (stack.pop(), stack.pop());
                    stack.push(Value::Number(left.number() * right.number()));
                }
                Op::CallFunction => {
                    let name = stack.pop().text();
                    self.call(shared, Some(clip), &name, &mut stack);
                }
                Op::CallMethod => {
                    let name = stack.pop().text();
                    let object = self.clip_of(&stack.pop());
                    self.call(shared, object, &name, &mut stack);
                }
                Op::Stop => self.set_playing(clip, false),
                Op::Play => self.set_playing(clip, true),
                Op::NextFrame => {
                    let next = self.frame(clip).saturating_add(1);
                    self.go(shared, clip, next, false);
                }
                Op::PreviousFrame => {
                    let last = self.frame(clip).saturating_sub(1);
                    self.go(shared, clip, last, false);
                }
                Op::GotoFrame(frame) => self.go(shared, clip, *frame, false),
                Op::GotoLabel(label) => self.go_label(shared, clip, label, false),
                Op::GotoValue { play, offset } => {
                    let to = stack.pop();
                    self.go_value(shared, clip, &to, *offset, *play);
                }
            }
        }
    }

    fn clip_of(&self, value: &Value) -> Option<usize> {
        match value {
            Value::Clip(index, generation) if self.clips[*index].generation == *generation => {
                Some(*index)
            }
            _ => None,
        }
    }

    /// Go to a frame by its number from 1, or by its label.
    fn go_value(&mut self, shared: &Shared, clip: usize, to: &Value, offset: u16, play: bool) {
        let number = to.number();
        if number.is_finite() {
            let frame = (number + f64::from(offset) - 1.0).clamp(0.0, 65_535.0);
            self.go(shared, clip, frame as u16, play);
        } else if let Value::Text(label) = to {
            self.go_label(shared, clip, label, play);
        }
    }

    /// Call one of the functions that move a timeline. Its inputs are on the
    /// stack, below their count.
    fn call(&mut self, shared: &Shared, clip: Option<usize>, name: &str, stack: &mut Stack) {
        let count = stack.pop().number().clamp(0.0, 64.0) as usize;
        let mut first = Value::Undefined;
        for at in 0..count {
            let value = stack.pop();
            if at == 0 {
                first = value;
            }
        }
        stack.push(Value::Undefined);
        let Some(clip) = clip else {
            return;
        };
        match name {
            "stop" => self.set_playing(clip, false),
            "play" => self.set_playing(clip, true),
            "gotoAndStop" => self.go_value(shared, clip, &first, 0, false),
            "gotoAndPlay" => self.go_value(shared, clip, &first, 0, true),
            _ => log_once(&format!("a script calls {name}, skipped")),
        }
    }

    fn member(&self, shared: &Shared, clip: usize, name: &str) -> Value {
        if let Some(child) = self.child(clip, name) {
            return Value::Clip(child, self.clips[child].generation);
        }
        let number = match name {
            "_x" => self.position(clip).x,
            "_y" => self.position(clip).y,
            "_xscale" => self.turn(clip).scale.x * 100.0,
            "_yscale" => self.turn(clip).scale.y * 100.0,
            "_rotation" => self.turn(clip).rotation.to_degrees(),
            "_alpha" => self.clips[clip].colour.mul[3] * 100.0,
            "_width" => self.size(shared, clip).x,
            "_height" => self.size(shared, clip).y,
            "_visible" => return Value::Bool(self.clips[clip].visible),
            "_currentframe" => f32::from(self.frame(clip)) + 1.0,
            "_totalframes" => match self.clips[clip].kind {
                Kind::Sprite { frames, .. } => f32::from(frames),
                _ => 1.0,
            },
            _ => {
                log_once(&format!("a script reads {name}, which is not there"));
                return Value::Undefined;
            }
        };
        Value::Number(f64::from(number))
    }

    fn set_member(&mut self, shared: &Shared, clip: usize, name: &str, value: &Value) {
        let number = value.number() as f32;
        if !number.is_finite() {
            return;
        }
        match name {
            "_x" => {
                let y = self.position(clip).y;
                self.set_position(clip, Vec2::new(number, y));
            }
            "_y" => {
                let x = self.position(clip).x;
                self.set_position(clip, Vec2::new(x, number));
            }
            "_xscale" => {
                let y = self.turn(clip).scale.y;
                self.set_scale(clip, Vec2::new(number * 0.01, y));
            }
            "_yscale" => {
                let x = self.turn(clip).scale.x;
                self.set_scale(clip, Vec2::new(x, number * 0.01));
            }
            "_rotation" => self.set_rotation(clip, number.to_radians()),
            "_alpha" => self.set_alpha(clip, number * 0.01),
            "_width" => self.set_width(shared, clip, number),
            "_height" => self.set_height(shared, clip, number),
            "_visible" => self.set_visible(clip, number != 0.0),
            _ => log_once(&format!("a script sets {name}, skipped")),
        }
    }
}
