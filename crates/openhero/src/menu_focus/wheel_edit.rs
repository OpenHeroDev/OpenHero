//! The ability wheel's edit mode. In the open wheel a click of the right stick
//! opens it, or a click of the mouse wheel. The wheel then stays without its
//! button, and the player rearranges what stands on it.
//!
//! - Both sticks, the D-pad and the mouse light a place. It stays lit when the
//!   stick is let go and the pointer goes back to the middle, so the same thumb
//!   can press a button.
//! - X picks up what stands there. X at another place swaps the two, and X at
//!   the same place puts it back. With a mouse that is the left button.
//! - LB and RB turn a ring that is too long to show every place at once.
//! - Y changes the buttons of the quick keys.
//! - A keeps the new order, and so does the Enter key.
//! - B, Start and the Escape key leave without the new order.
//!
//! Each place that a quick key uses shows that key's gamepad button. It shows a
//! number if no gamepad button has the key, or while the player uses the mouse
//! and the keyboard. Outside the edit mode no place shows anything. The middle
//! of the open wheel shows the same for the lit entry ([`quick_key`]), and the
//! way in here while nothing is lit ([`way_in`]).
//!
//! # The buttons of the quick keys
//!
//! After Y only the sticks and the mouse light a place, because the next
//! gamepad button that the player presses belongs to the lit place's quick key.
//! The changes wait in a draft, and the wheel shows the draft's buttons.
//!
//! - A saves the draft in the controls that the Key Bindings menu shows.
//! - B throws the draft away.
//! - Start throws it away too, and leaves the edit mode.
//!
//! A and B go back to the order of the wheel. What A saved here stays, also
//! when the player leaves the order without saving it.
//!
//! A free button goes to the quick key at once. So does the button of another
//! quick key if the lit one has none. In all other cases the button belongs to
//! another action, and the player says first what happens:
//!
//! - A swaps the two buttons, as the Key Bindings menu does ([`rebind`]).
//! - X puts the quick key on a hold of the button, and its tap stays.
//! - B changes nothing.
//!
//! A button that the player holds down for longer brings up the same question,
//! also if it is free ([`PadCatch`]). A and B save and go back here, so a
//! quick key can have them only together with a held button, such as LB. The Key
//! Bindings menu has the same rule.
//!
//! The edit mode is a window of the menus, as [`super::ring`] is. The menus have
//! the gamepad while it is open, so its buttons do nothing in the game, and the
//! left stick does not move the character. It keeps the gamepad when a fight
//! starts.

use bevy::input::InputSystems;
use bevy::input::gamepad::Gamepad;
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use input::options::{CombatStyle, PAD};
use input::{Action, Binding, Modifiers, PadButton, Profile, Source};
use openhero_state::menu_pad::ButtonChanges;
use play::wheel::Wheel;
use viewer::wheel_places::WheelSlot;
use viewer_combat::combat_input::quick_key_place;

use super::device::{MenuPad, Role};
use super::nav::Dir;
use super::ring::{Thumb, allowed, place, screen_of};
use super::symbols::{self, Family, PadSymbols};
use super::{
    Closer, Layer, MenuDevice, MenuFocus, MenuFocusSet, MenuFocusSettings, MenuTargets,
    MenuWindows, OpenWindow, WindowTraits,
};
use crate::flash::ability_wheel::{
    self, Buttons, Dots, Edit, Icons, Middle, Picture, Question, Tag,
};
use crate::flash::inventory_ui::PlayerInventory;
use crate::flash::preferences_ui::model::{
    Caught, PadCatch, action_name, held_on, hold_for, quick_key_action, rebind, save_or_back,
};
use crate::flash::{GameUiFont, GameUiFontBold};

/// The edit mode's name among the windows.
pub(crate) const WHEEL_EDIT_ID: &str = "openhero_wheel_edit";

/// How many places LB and RB turn a long ring by.
const TURN: i32 = 4;

/// How many quick keys the keyboard has. Their places have a number when no
/// gamepad button belongs to them.
const QUICK_KEYS: usize = 12;

/// A stick points at a place from this push on. The drift of a worn stick stays
/// below it.
const TAKES: f32 = 0.5;
/// The stick that points goes on until it is pushed less than this.
const KEEPS: f32 = 0.4;
/// The other stick takes over when it is pushed this much further.
const FURTHER: f32 = 0.25;

/// Which stick points. Both sticks can, but only one at a time, so the drift of
/// one does not move what the player chooses with the other.
#[derive(Debug, Default)]
struct Sticks {
    /// 0 is the left stick and 1 the right one.
    using: Option<usize>,
    thumb: Thumb,
}

impl Sticks {
    /// The push of the stick in use, or zero if the player uses none. It is
    /// `None` while that stick springs back without the thumb, because its
    /// direction means nothing then.
    fn push(&mut self, sticks: [Vec2; 2], seconds: f32) -> Option<Vec2> {
        let far = |at: usize| sticks[at].length();
        let before = self.using;
        self.using = before.filter(|at| far(*at) >= KEEPS);
        let needs = self.using.map_or(TAKES, |at| TAKES.max(far(at) + FURTHER));
        let others = (0..sticks.len()).filter(|at| far(*at) >= needs);
        if let Some(furthest) = others.max_by(|a, b| far(*a).total_cmp(&far(*b))) {
            self.using = Some(furthest);
        }
        if self.using.is_some() && self.using != before {
            self.thumb = Thumb::default();
        }
        let push = self.using.map_or(Vec2::ZERO, |at| sticks[at]);
        let left = self.thumb.has_left(push, seconds);
        (self.using.is_none() || !left).then_some(push)
    }
}

/// What the player's hands do in one frame.
#[derive(Debug, Clone, Default, PartialEq)]
struct Hands {
    /// The D-pad's step along the ring. 1 is clockwise.
    step: i32,
    /// The left and the right stick, up positive.
    sticks: [Vec2; 2],
    /// The mouse's motion in parts of the screen's height, while the mouse is
    /// in use.
    motion: Vec2,
    /// LB is -1 and RB is 1.
    turn: i32,
    /// The left mouse button.
    click: bool,
    /// A, or the Enter key.
    accept: bool,
    /// X.
    second: bool,
    /// Y.
    options: bool,
    /// B, or the Escape key.
    back: bool,
    start: bool,
    /// The gamepad button that the player gave to the lit place's quick key.
    caught: Option<Caught>,
    seconds: f32,
}

/// How the edit mode ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Save,
    Cancel,
}

/// What the hint bar has to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Editing {
    Order {
        carries: bool,
        /// The ring does not show every place at once.
        turns: bool,
    },
    Buttons,
    Asks {
        /// The button is free, and the player held it for longer.
        free: bool,
        /// The quick key can have a hold of the button.
        hold: bool,
    },
}

/// What the player changes.
#[derive(Debug, Default)]
enum Stage {
    /// What stands where.
    #[default]
    Order,
    /// The gamepad buttons of the quick keys.
    Buttons,
    /// The same, and the player has to answer a question first.
    Asks(Box<Ask>),
}

/// What the player has to answer before a quick key gets a button.
#[derive(Debug)]
struct Ask {
    title: String,
    text: String,
    /// Nothing else uses the button.
    free: bool,
    press: Answer,
    /// Or why the quick key cannot have a hold of the button.
    hold: Result<Answer, String>,
}

/// One answer to the question.
#[derive(Debug)]
struct Answer {
    /// What it does, in the question.
    label: String,
    /// The draft after it.
    pad: Profile,
    /// What the middle of the wheel says then.
    said: String,
}

#[derive(Resource, Default)]
pub(super) struct WheelEdit {
    wheel: Wheel,
    /// What stands in each place.
    order: Vec<WheelSlot>,
    /// The order when the edit mode opened.
    before: Vec<WheelSlot>,
    /// The place whose entry the player picked up.
    carried: Option<usize>,
    sticks: Sticks,
    stage: Stage,
    /// The gamepad's controls with the quick keys' new buttons, until the
    /// player saves them.
    draft: Profile,
    /// The button that the player holds down for a quick key.
    catch: PadCatch,
    /// What came of the last button, until the player does something else.
    said: Option<String>,
    /// The controls have changed and have to be saved.
    rebound: bool,
}

impl WheelEdit {
    pub(super) fn now(&self) -> Option<Editing> {
        self.wheel.open.then(|| match &self.stage {
            Stage::Order => Editing::Order {
                carries: self.carried.is_some(),
                turns: self.wheel.ring().turns,
            },
            Stage::Buttons => Editing::Buttons,
            Stage::Asks(ask) => Editing::Asks {
                free: ask.free,
                hold: ask.hold.is_ok(),
            },
        })
    }

    /// The controls with the quick keys' new buttons, while the player changes
    /// them.
    fn draft(&self) -> Option<&Profile> {
        (!matches!(self.stage, Stage::Order)).then_some(&self.draft)
    }

    fn open(&mut self, order: Vec<WheelSlot>) {
        let mut wheel = Wheel::default();
        wheel.set_entries(vec![order.len()], vec![0; order.len()]);
        wheel.open();
        wheel.stays_lit = true;
        *self = Self {
            wheel,
            before: order.clone(),
            order,
            ..default()
        };
    }

    /// Lights the place `steps` further along the ring.
    fn walk(&mut self, steps: i32) {
        let shown = self.wheel.ring().entries;
        if shown.is_empty() {
            return;
        }
        let goal = match shown.iter().position(|place| place.lit) {
            Some(lit) => (lit as i32 + steps).rem_euclid(shown.len() as i32) as usize,
            None => 0,
        };
        self.wheel.choose(shown[goal].index);
    }

    /// A stick or the mouse lights a place.
    fn light(&mut self, hands: &Hands) {
        self.wheel.point(hands.motion.x, hands.motion.y);
        if let Some(push) = self.sticks.push(hands.sticks, hands.seconds) {
            self.wheel.stick(push.x, -push.y);
        }
        // The pointer goes back to the middle when the stick is let go.
        self.wheel.tick(hands.seconds);
    }

    /// Works out one frame. `pad` has the buttons of the quick keys.
    fn step(&mut self, hands: &Hands, pad: &mut Profile, style: CombatStyle) -> Option<End> {
        match &self.stage {
            Stage::Order => return self.arrange(hands, pad),
            Stage::Buttons if hands.start => return Some(End::Cancel),
            Stage::Buttons if hands.back => {
                (self.stage, self.said) = (Stage::Order, None);
            }
            Stage::Buttons if hands.accept => {
                let changed = self.draft.binds != pad.binds;
                if changed {
                    pad.clone_from(&self.draft);
                    self.rebound = true;
                }
                self.said = changed.then(|| "The buttons are saved.".into());
                self.stage = Stage::Order;
            }
            Stage::Buttons => self.change_button(hands, style),
            Stage::Asks(ask) => {
                let answer = match &ask.hold {
                    _ if hands.accept => Some(&ask.press),
                    Ok(hold) if hands.second => Some(hold),
                    _ => None,
                };
                if let Some(answer) = answer {
                    self.draft.clone_from(&answer.pad);
                    self.said = Some(answer.said.clone());
                }
                if answer.is_some() || hands.back {
                    self.stage = Stage::Buttons;
                }
            }
        }
        None
    }

    /// The player rearranges what stands on the wheel.
    fn arrange(&mut self, hands: &Hands, pad: &Profile) -> Option<End> {
        if hands.back || hands.start {
            return Some(End::Cancel);
        }
        let lit = self.wheel.lit;
        if hands.step != 0 {
            self.walk(hands.step);
        }
        self.light(hands);
        self.wheel.scroll(hands.turn * TURN);
        let takes = hands.second || hands.click;
        if takes || self.wheel.lit != lit {
            self.said = None;
        }
        if let Some(lit) = self.wheel.lit.filter(|_| takes) {
            match self.carried.take() {
                None => self.carried = Some(lit),
                // The same place puts it back.
                Some(from) => self.order.swap(from, lit),
            }
        }
        if hands.options {
            (self.stage, self.carried, self.said) = (Stage::Buttons, None, None);
            self.draft.clone_from(pad);
            self.catch = PadCatch::default();
            // A long ring turns back to the places with quick keys.
            let first = self.wheel.ring().entries.first().map_or(0, |p| p.index);
            self.wheel.scroll(-(first as i32));
        }
        hands.accept.then_some(End::Save)
    }

    /// The button that the player pressed goes to the lit place's quick key, or
    /// a question comes up first.
    fn change_button(&mut self, hands: &Hands, style: CombatStyle) {
        let lit = self.wheel.lit;
        self.light(hands);
        if self.wheel.lit != lit {
            self.said = None;
        }
        let (Some(at), Some(Caught { press: new, long })) = (self.wheel.lit, &hands.caught) else {
            return;
        };
        let (old, action) = match bound_at(&self.draft, at) {
            Some((binding, action)) => (Some(binding.clone()), action),
            None => match quick_key_action(at, style) {
                Some(action) => (None, action),
                None => return,
            },
        };
        let (key, button) = (named(action), spoken(new));
        if !long && self.draft.binds.get(new) == Some(&action) {
            self.said = Some(format!("{key} is on {button} already."));
            return;
        }
        let mut after = self.draft.clone();
        let rebound = match rebind(&mut after, action, old.as_ref(), new.clone()) {
            Ok(rebound) => rebound,
            Err(why) => {
                self.said = Some(why);
                return;
            }
        };
        let mut said = format!("{key} is on {button} now.");
        let other = rebound.gone.first().copied();
        let mut label = match other.map(|other| (other, named(other))) {
            None => format!("Press {button} for {key}."),
            Some((other, name)) => match &rebound.swapped {
                Some(got) => {
                    let got = spoken(got);
                    said += &format!(" {name} is on {got} now.");
                    format!("Swap the buttons. {name} gets {got}.")
                }
                None => {
                    if !after.has_action(other) {
                        said += &format!(" {name} has no button now.");
                    }
                    let why = rebound.refused.as_ref().map_or(String::new(), |_| {
                        format!(
                            ", because a quick key cannot have {} by itself",
                            save_or_back()
                        )
                    });
                    format!("Take {button}. {name} loses it{why}.")
                }
            },
        };
        for more in &rebound.pushed {
            label += &format!(" {} loses its button.", named(*more));
        }
        // Nothing is lost if the button only moves between two quick keys.
        let moves = old.is_none() && matches!(other, Some(Action::Slot { .. }));
        if !long && (other.is_none() || moves) {
            (self.draft, self.said) = (after, Some(said));
            return;
        }

        let hold = hold_of(&self.draft, action, new, &button).and_then(|held| {
            let mut after = self.draft.clone();
            rebind(&mut after, action, old.as_ref(), held)?;
            let stays = other.map(|other| format!(" A tap stays {}.", named(other)));
            Ok(Answer {
                label: format!("Hold {button} for {key}.{}", stays.unwrap_or_default()),
                pad: after,
                said: format!("{key} is on a hold of {button} now."),
            })
        });
        let (title, text) = match other {
            Some(other) => (
                format!("{button} is already in use"),
                format!("{button} is the button for {}.", named(other)),
            ),
            None => (
                "Hold or press?".into(),
                format!("You held {button} down for longer."),
            ),
        };
        self.stage = Stage::Asks(Box::new(Ask {
            title,
            text,
            free: other.is_none(),
            press: Answer {
                label,
                pad: after,
                said,
            },
            hold,
        }));
    }

    /// What the middle says about the lit place. `key` says whether the place
    /// has a quick key.
    fn note(&self, key: bool) -> String {
        if let Some(said) = &self.said {
            return said.clone();
        }
        if !matches!(self.stage, Stage::Order) {
            return if key {
                "Press a button for it, or hold the button longer to use a hold.".into()
            } else {
                "Only the first 12 places have a quick key.".into()
            };
        }
        let does = match self.carried {
            None => "pick it up".to_string(),
            Some(from) if self.wheel.lit == Some(from) => "put it back".into(),
            Some(from) => match self.order[from] {
                WheelSlot::Ability(id) => {
                    format!("swap it with {}", crate::armory::effect_text(id).name)
                }
                WheelSlot::Items(_) => "swap it with the items".into(),
            },
        };
        if symbols::pad_in_use() {
            symbols::press_to(Role::Second, &does)
        } else {
            format!("Click to {does}.")
        }
    }

    /// What the middle says while no place is lit.
    fn idle(&self, by_pad: bool) -> Middle {
        let (name, note) = match &self.stage {
            Stage::Order if by_pad => (
                "Edit the ability wheel",
                "Choose a place with a stick or the D-pad.",
            ),
            Stage::Order => (
                "Edit the ability wheel",
                "Move the mouse to choose a place.",
            ),
            _ => ("Change buttons", "Choose an ability with a stick."),
        };
        Middle {
            name: Some(name.into()),
            note: Some(note.into()),
            ..default()
        }
    }

    /// The question that the player has to answer.
    fn question(&self, symbols: PadSymbols) -> Option<Question> {
        let Stage::Asks(ask) = &self.stage else {
            return None;
        };
        let hold = match &ask.hold {
            Ok(hold) => (Some(symbols.of(Role::Second)), hold.label.clone()),
            Err(why) => (None, why.clone()),
        };
        Some(Question {
            title: ask.title.clone(),
            text: ask.text.clone(),
            answers: vec![
                (Some(symbols.of(Role::Accept)), ask.press.label.clone()),
                hold,
                (Some(symbols.of(Role::Back)), "Cancel".into()),
            ],
            family: symbols.family,
        })
    }
}

/// The hold of a button for the quick key `action`, or why it cannot have it.
fn hold_of(pad: &Profile, action: Action, new: &Binding, button: &str) -> Result<Binding, String> {
    let held = hold_for(pad, action, new).map_err(|other| {
        let other = named(other);
        format!("{button} has no room for a hold, because {other} starts at the press.")
    })?;
    match pad.binds.get(&held) {
        Some(other) if *other != action => Err(format!(
            "A hold of {button} is already the button for {}.",
            named(*other)
        )),
        _ => Ok(held),
    }
}

/// An action in a sentence of the edit mode.
fn named(action: Action) -> String {
    match action {
        Action::Slot { bar, slot } => format!("Quick Key {}", quick_key_place(bar, slot) + 1),
        other => action_name(other),
    }
}

/// A gamepad button in a sentence, with what is held for it.
fn spoken(binding: &Binding) -> String {
    let Some(buttons) = buttons_in(binding) else {
        return symbols::source_name(&binding.source);
    };
    let family = symbols::family_in_words();
    let names = buttons.names.iter().map(|b| symbols::name(family, *b));
    let names = names.collect::<Vec<_>>().join(" + ");
    if buttons.hold {
        format!("a hold of {names}")
    } else {
        names
    }
}

/// The gamepad buttons of a binding.
fn buttons_in(binding: &Binding) -> Option<Buttons> {
    use PadButton as P;
    let (button, hold) = match binding.source {
        Source::Pad(button) => (button, false),
        Source::PadHold(button) => (button, true),
        _ => return None,
    };
    let when = binding.when;
    let held = [
        (when.lt, P::LeftTrigger),
        (when.rt, P::RightTrigger),
        (when.lb, P::LeftBumper),
        (when.rb, P::RightBumper),
    ];
    let held = held.into_iter().filter(|(held, _)| *held).map(|(_, b)| b);
    Some(Buttons {
        names: held.chain([button]).collect(),
        hold,
    })
}

/// The gamepad's binding for the quick key that uses a place. A quick key with
/// several has the one with the fewest buttons, and a press before a hold.
fn bound_at(pad: &Profile, at: usize) -> Option<(&Binding, Action)> {
    let found = pad.binds.iter().filter_map(|(binding, action)| {
        let Action::Slot { bar, slot } = *action else {
            return None;
        };
        let buttons = buttons_in(binding).filter(|_| quick_key_place(bar, slot) == at)?;
        let order = (buttons.names.len(), buttons.hold, format!("{buttons:?}"));
        Some((order, binding, *action))
    });
    let (_, binding, action) = found.min_by(|a, b| a.0.cmp(&b.0))?;
    Some((binding, action))
}

/// How a place shows its quick key. `pad` is there while the player uses the
/// gamepad.
fn tag(pad: Option<(&Profile, Family)>, at: usize) -> Option<Tag> {
    let buttons = pad.and_then(|(pad, family)| Some((family, buttons_in(bound_at(pad, at)?.0)?)));
    match buttons {
        Some((family, buttons)) => Some(Tag::Buttons(family, buttons)),
        None => (at < QUICK_KEYS).then_some(Tag::Number(at + 1)),
    }
}

/// The quick key that uses `slot`, for the middle of the open wheel.
pub(crate) fn quick_key(g: &crate::Game, slot: WheelSlot, family: Family) -> Option<Tag> {
    let at = g.wheel_places.now.iter().position(|place| *place == slot)?;
    let by_pad = g.frame.last_device == input::Device::Gamepad;
    let pad = g.mapper.profiles.get(PAD).filter(|_| by_pad);
    tag(pad.map(|pad| (pad, family)), at)
}

/// How to get to the edit mode, for the middle of the open wheel while nothing
/// is lit.
pub(crate) fn way_in(g: &crate::Game, family: Family) -> Middle {
    if g.frame.last_device != input::Device::Gamepad {
        return Middle {
            note: Some("Click the mouse wheel to edit the wheel.".into()),
            ..default()
        };
    }
    let click = Buttons {
        names: vec![PadButton::RightStick],
        hold: false,
    };
    Middle {
        quick: Some(Tag::Buttons(family, click)),
        note: Some("Edit the wheel".into()),
        ..default()
    }
}

pub(crate) struct WheelEditPlugin;

impl Plugin for WheelEditPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WheelEdit>()
            .add_systems(
                PreUpdate,
                run.after(InputSystems)
                    .before(MenuFocusSet::Read)
                    .run_if(resource_exists::<crate::Game>)
                    .run_if(resource_exists::<UiScale>),
            )
            .add_systems(
                Update,
                draw.run_if(resource_exists::<UiScale>)
                    .run_if(resource_exists::<Assets<Image>>),
            );
    }
}

/// The devices, as the edit mode reads them.
#[derive(bevy::ecs::system::SystemParam)]
struct Devices<'w, 's> {
    pads: Query<'w, 's, &'static Gamepad>,
    keys: ResMut<'w, ButtonInput<KeyCode>>,
    mouse: Res<'w, ButtonInput<MouseButton>>,
    motion: Res<'w, AccumulatedMouseMotion>,
    time: Res<'w, Time<Real>>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    ui_scale: Res<'w, UiScale>,
}

impl Devices<'_, '_> {
    /// Whether a key went down. The game does not see the press then.
    fn take(&mut self, key: KeyCode) -> bool {
        self.keys.clear_just_pressed(key)
    }

    fn hands(&mut self, settings: &MenuFocusSettings, by_mouse: bool) -> Hands {
        let pad = MenuPad::read(self.pads, settings);
        let height = self.windows.single().map_or(1080.0, Window::height);
        let [enter, number_enter, escape] =
            [KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Escape].map(|key| self.take(key));
        Hands {
            step: match pad.direction() {
                Some(Dir::Right | Dir::Down) => 1,
                Some(Dir::Left | Dir::Up) => -1,
                None => 0,
            },
            sticks: self.sticks(),
            motion: if by_mouse {
                self.motion.delta / height.max(1.0)
            } else {
                Vec2::ZERO
            },
            turn: i32::from(pad.has(Role::Tab(1))) - i32::from(pad.has(Role::Tab(-1))),
            click: self.mouse.just_pressed(MouseButton::Left),
            accept: pad.has(Role::Accept) || enter || number_enter,
            second: pad.has(Role::Second),
            options: pad.has(Role::Options),
            back: pad.has(Role::Back) || escape,
            start: pad.has(Role::Start),
            caught: None,
            seconds: self.time.delta_secs().min(0.25),
        }
    }

    /// The left and the right stick, up positive. All connected gamepads count
    /// as one, and the stick that is tilted furthest counts.
    fn sticks(&self) -> [Vec2; 2] {
        let mut out = [Vec2::ZERO; 2];
        for pad in &self.pads {
            for (out, stick) in out.iter_mut().zip([pad.left_stick(), pad.right_stick()]) {
                if stick.length_squared() > out.length_squared() {
                    *out = stick;
                }
            }
        }
        out
    }

    /// The button that the player gives to a quick key.
    fn caught(
        &self,
        pad: &Profile,
        settings: &MenuFocusSettings,
        catch: &mut PadCatch,
        seconds: f32,
    ) -> Option<Caught> {
        let mut changes = ButtonChanges::read(self.pads);
        // A and B save and go back, unless a button is held that makes a chord
        // of them.
        let chord = chord_held(pad, held_on(self.pads));
        changes
            .down
            .retain(|button| match Role::of(*button, settings.swap_a_and_b) {
                Some(Role::Start) => false,
                Some(Role::Accept | Role::Back) => chord,
                _ => true,
            });
        catch.step(&changes, held_on(self.pads), pad, seconds)
    }
}

/// Whether a button is held that makes a chord of A or B.
fn chord_held(pad: &Profile, held: Modifiers) -> bool {
    pad.chord_for(&Source::Pad(PadButton::South), held) != Modifiers::NONE
}

#[allow(clippy::too_many_arguments)]
fn run(
    mut game: ResMut<crate::Game>,
    mut devices: Devices,
    settings: Res<MenuFocusSettings>,
    focus: Res<MenuFocus>,
    loading: Query<(), With<crate::LoadingScreen>>,
    (mut windows, mut targets): (ResMut<MenuWindows>, ResMut<MenuTargets>),
    mut edit: ResMut<WheelEdit>,
) {
    let asked = std::mem::take(&mut game.wheel_places.edit_asked);
    // With the menu focus switched off, the edit mode could not have the gamepad.
    let may = settings.enabled
        && game.menu.gameplay.ability_wheel
        && allowed(&game, &windows, !loading.is_empty(), WHEEL_EDIT_ID);
    if edit.now().is_none() {
        if !asked || !may {
            return;
        }
        edit.open(ability_wheel::places(&game).1);
        let scale = game.menu.hud_scale_value();
        let radius = edit.wheel.ring().radius;
        let window = devices.windows.single().ok();
        // B and Start are read here, because B does not always close it.
        let mut wheel = OpenWindow::new(WHEEL_EDIT_ID)
            .layer(Layer::List)
            .closer(Closer::Never)
            .rect(window.map(|w| place(w, &devices.ui_scale, scale, radius)));
        wheel.keeps_pad = true;
        windows.open(wheel);
        let traits = WindowTraits {
            own_stick: true,
            ..default()
        };
        targets.set_traits(WHEEL_EDIT_ID, traits);
        game.wheel_places.editing = true;
        return;
    }
    let style = game.style;
    let end = match game.mapper.profiles.get_mut(PAD) {
        Some(pad) if may && focus.has_pad() => {
            let by_mouse = focus.device() == MenuDevice::Mouse;
            let edit = &mut *edit;
            let mut hands = devices.hands(&settings, by_mouse);
            if matches!(edit.stage, Stage::Buttons) {
                let (draft, catch) = (&edit.draft, &mut edit.catch);
                hands.caught = devices.caught(draft, &settings, catch, hands.seconds);
                // LB with A is a button for a quick key, and it does not save.
                if chord_held(draft, held_on(devices.pads)) {
                    (hands.accept, hands.back) = (false, false);
                }
            }
            edit.step(&hands, pad, style)
        }
        _ => Some(End::Cancel),
    };
    if std::mem::take(&mut edit.rebound) {
        (openhero_state::hooks().save_profiles)(&mut game);
    }
    let Some(end) = end else { return };
    edit.wheel.cancel();
    windows.close(WHEEL_EDIT_ID);
    game.wheel_places.editing = false;
    if end == End::Save && edit.order != edit.before {
        game.wheel_places.layout.clone_from(&edit.order);
        crate::charselect::save_loadouts(&game);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw(
    mut commands: Commands,
    edit: Res<WheelEdit>,
    game: Option<Res<crate::Game>>,
    inventory: Option<Res<PlayerInventory>>,
    (symbols, install): (Res<PadSymbols>, Option<Res<viewer::SharedInstall>>),
    windows: Query<&Window, With<PrimaryWindow>>,
    ui_scale: Res<UiScale>,
    (font, bold): (Option<Res<GameUiFont>>, Option<Res<GameUiFontBold>>),
    mut images: ResMut<Assets<Image>>,
    mut dots: Dots,
    (mut picture, mut icons): (Local<Picture>, Local<Icons>),
) {
    let (true, Some(game), Ok(window)) = (edit.wheel.open, game, windows.single()) else {
        picture.hide(&mut commands);
        return;
    };
    let by_pad = symbols::pad_in_use();
    let pad = edit.draft().or_else(|| game.mapper.profiles.get(PAD));
    let pad = pad.filter(|_| by_pad).map(|pad| (pad, symbols.family));
    let tags: Vec<_> = (0..edit.order.len()).map(|at| tag(pad, at)).collect();
    let quick = edit.wheel.lit.and_then(|lit| tags.get(lit)?.clone());
    let shown = Edit {
        order: &edit.order,
        carried: edit.carried,
        tags: &tags,
        note: edit.note(quick.is_some()),
        // While the player rearranges the wheel, it only stands beside the
        // place.
        quick: quick.filter(|_| !matches!(edit.stage, Stage::Order)),
        idle: edit.idle(by_pad),
        question: edit.question(*symbols),
    };
    let view = ability_wheel::edit_view(
        &game,
        inventory.as_deref(),
        screen_of(window, &ui_scale),
        edit.wheel.ring(),
        &shown,
        |name| icons.get(name, install.as_deref(), &mut images),
    );
    let fonts = [
        font.and_then(|f| f.0.clone()),
        bold.and_then(|f| f.0.clone()),
    ];
    picture.show(&mut commands, fonts, view, edit.wheel.pointer, &mut dots);
}

#[cfg(test)]
mod tests {
    use super::*;
    use play::AbilityId;

    const FRAME: f32 = 1.0 / 60.0;

    fn slots(numbers: &[u64]) -> Vec<WheelSlot> {
        let ability = |n: &u64| WheelSlot::Ability(AbilityId(*n));
        numbers.iter().map(ability).collect()
    }

    fn opened(count: u64) -> WheelEdit {
        let mut edit = WheelEdit::default();
        edit.open(slots(&(0..count).collect::<Vec<_>>()));
        edit
    }

    fn idle() -> Hands {
        Hands {
            seconds: FRAME,
            ..default()
        }
    }

    /// One frame that has nothing to do with the controls.
    fn step(edit: &mut WheelEdit, hands: Hands) -> Option<End> {
        edit.step(&hands, &mut Profile::default(), CombatStyle::Action)
    }

    fn walk(edit: &mut WheelEdit, steps: i32) {
        for _ in 0..steps.abs() {
            let by = steps.signum();
            assert_eq!(step(edit, Hands { step: by, ..idle() }), None);
        }
    }

    fn pick(edit: &mut WheelEdit) {
        let second = true;
        assert_eq!(step(edit, Hands { second, ..idle() }), None);
    }

    #[test]
    fn picking_up_and_putting_down_swaps_two_places() {
        let mut edit = opened(8);
        // Nothing is lit yet, so there is nothing to pick up.
        pick(&mut edit);
        assert_eq!(edit.carried, None);
        walk(&mut edit, 1);
        assert_eq!(edit.wheel.lit, Some(0));
        pick(&mut edit);
        assert_eq!(edit.carried, Some(0));
        walk(&mut edit, 3);
        assert_eq!(edit.wheel.lit, Some(3));
        assert_eq!(edit.order, edit.before);
        pick(&mut edit);
        assert_eq!(edit.order, slots(&[3, 1, 2, 0, 4, 5, 6, 7]));
        assert_eq!(edit.carried, None);
        // The D-pad goes around the ring in both directions.
        walk(&mut edit, -4);
        assert_eq!(edit.wheel.lit, Some(7));
        pick(&mut edit);
        pick(&mut edit);
        assert_eq!(edit.order, slots(&[3, 1, 2, 0, 4, 5, 6, 7]));
        let accept = true;
        let save = Hands { accept, ..idle() };
        assert_eq!(step(&mut edit, save.clone()), Some(End::Save));
        let (back, start) = (true, true);
        for hands in [
            Hands { back, ..save },
            Hands { back, ..idle() },
            Hands { start, ..idle() },
        ] {
            assert_eq!(step(&mut edit, hands), Some(End::Cancel));
        }
    }

    /// The two sticks for some frames.
    fn push(edit: &mut WheelEdit, left: Vec2, right: Vec2, frames: u32) {
        let sticks = [left, right];
        for _ in 0..frames {
            assert_eq!(step(edit, Hands { sticks, ..idle() }), None);
        }
    }

    #[test]
    fn a_place_stays_lit_while_the_thumb_goes_to_x() {
        // Both sticks do the same.
        for right in [false, true] {
            let mut edit = opened(20);
            let pushed = |edit: &mut WheelEdit, stick, frames| {
                let other = Vec2::ZERO;
                let sides = if right {
                    (other, stick)
                } else {
                    (stick, other)
                };
                push(edit, sides.0, sides.1, frames);
            };
            pushed(&mut edit, Vec2::X, 5);
            let lit = edit.wheel.lit;
            assert!(lit.is_some());
            assert!(edit.wheel.pointer[0] > 0.1);
            // The stick springs back and swings a little to one side. Then the
            // pointer is in the middle again.
            pushed(&mut edit, Vec2::new(0.55, 0.35), 1);
            pushed(&mut edit, Vec2::ZERO, 30);
            assert_eq!((edit.wheel.pointer, edit.wheel.lit), ([0.0; 2], lit));
            pick(&mut edit);
            assert_eq!(edit.carried, lit);
            // The D-pad leaves the pointer there.
            walk(&mut edit, 1);
            assert_ne!(edit.wheel.lit, lit);
            assert_eq!(edit.wheel.pointer, [0.0; 2]);
        }
    }

    #[test]
    fn the_drift_of_one_stick_does_not_move_what_the_other_chooses() {
        let lit_by = |left, right| {
            let mut edit = opened(20);
            push(&mut edit, left, right, 5);
            (edit.wheel.lit, edit.wheel.pointer)
        };
        let none = Vec2::ZERO;
        let drift = Vec2::new(-0.3, 0.3);
        // Drift alone lights nothing.
        assert_eq!(lit_by(drift, none), (None, [0.0; 2]));
        assert_eq!(lit_by(none, drift), (None, [0.0; 2]));
        for stick in [Vec2::X, Vec2::Y, Vec2::new(0.1, -0.5)] {
            let alone = lit_by(none, stick);
            assert!(alone.0.is_some(), "{stick}");
            assert_eq!(lit_by(stick, none), alone);
            assert_eq!(lit_by(drift, stick), alone);
            assert_eq!(lit_by(stick, drift), alone);
        }
        // The stick in use goes on, also where it is pushed less than the
        // other one drifts.
        let mut edit = opened(20);
        push(&mut edit, none, Vec2::X, 5);
        let lit = edit.wheel.lit;
        push(&mut edit, drift, Vec2::new(0.41, 0.0), 5);
        assert_eq!(edit.wheel.lit, lit);
        // After it is let go, the drift of the other one does nothing.
        push(&mut edit, drift, none, 30);
        assert_eq!((edit.wheel.pointer, edit.wheel.lit), ([0.0; 2], lit));
        // A real push of the other one takes over at once.
        push(&mut edit, -Vec2::X, Vec2::new(0.45, 0.0), 1);
        assert_eq!(edit.wheel.lit, lit_by(-Vec2::X, none).0);
        assert_ne!(edit.wheel.lit, lit);
    }

    #[test]
    fn a_long_ring_turns_and_keeps_what_is_carried() {
        let mut edit = opened(34);
        let turns = |edit: &WheelEdit| edit.wheel.ring().turns;
        assert!(turns(&edit) && !turns(&opened(28)));
        walk(&mut edit, 1);
        pick(&mut edit);
        let turn = Hands { turn: 1, ..idle() };
        for _ in 0..8 {
            step(&mut edit, turn.clone());
        }
        let to = edit.wheel.lit.unwrap();
        assert_eq!(to, 32);
        pick(&mut edit);
        assert_eq!(edit.order[32], slots(&[0])[0]);
        assert_eq!(edit.order[0], slots(&[32])[0]);
        // For the buttons it turns back to the places with quick keys.
        let options = true;
        step(&mut edit, Hands { options, ..idle() });
        assert_eq!(edit.now(), Some(Editing::Buttons));
        assert_eq!(edit.wheel.ring().entries[0].index, 0);
        assert_eq!(edit.wheel.lit, Some(0));
    }

    /// A press of a gamepad button.
    fn tap(button: PadButton) -> Binding {
        Binding {
            source: Source::Pad(button),
            when: Modifiers::NONE,
        }
    }

    fn slot(slot: u8) -> Action {
        Action::Slot { bar: 0, slot }
    }

    #[test]
    fn a_place_shows_the_button_of_its_quick_key_or_its_number() {
        let left = Modifiers {
            lt: true,
            ..Modifiers::NONE
        };
        let chord = |button, when| Binding {
            when,
            ..tap(button)
        };
        let mut pad = Profile::default();
        pad.binds.insert(tap(PadButton::LeftBumper), slot(3));
        // The fifth quick key of a gamepad is the first one of its second bar.
        let fifth = Action::Slot { bar: 1, slot: 0 };
        pad.binds.insert(chord(PadButton::South, left), fifth);
        pad.binds.insert(chord(PadButton::North, left), slot(1));
        pad.binds.insert(tap(PadButton::DPadUp), slot(1));
        pad.binds
            .insert(tap(PadButton::West).held().unwrap(), slot(2));
        let family = Family::SteamDeck;
        let shown = |at| tag(Some((&pad, family)), at);
        let buttons = |names: &[PadButton], hold| {
            let names = names.to_vec();
            Some(Tag::Buttons(family, Buttons { names, hold }))
        };
        assert_eq!(shown(0), Some(Tag::Number(1)));
        assert_eq!(shown(1), buttons(&[PadButton::DPadUp], false));
        assert_eq!(shown(2), buttons(&[PadButton::West], true));
        assert_eq!(shown(3), buttons(&[PadButton::LeftBumper], false));
        let both = [PadButton::LeftTrigger, PadButton::South];
        assert_eq!(shown(4), buttons(&both, false));
        assert_eq!(shown(11), Some(Tag::Number(12)));
        // There are 12 quick keys.
        assert_eq!(shown(12), None);
        // Without a gamepad there are only numbers.
        assert_eq!(tag(None, 3), Some(Tag::Number(4)));
    }

    #[test]
    fn the_open_wheel_shows_a_button_or_the_number_and_the_way_in() {
        let mut game = openhero_state::new_game(false);
        let pad = game.mapper.profiles.get_mut(PAD).unwrap();
        pad.binds.clear();
        pad.binds.insert(tap(PadButton::LeftBumper), slot(3));
        game.wheel_places.now = slots(&[10, 20, 30, 40]);
        let family = Family::SteamDeck;
        let shown = |game: &crate::Game, number| {
            quick_key(game, WheelSlot::Ability(AbilityId(number)), family)
        };
        game.frame.last_device = input::Device::KeyboardMouse;
        assert_eq!(shown(&game, 40), Some(Tag::Number(4)));
        assert_eq!(way_in(&game, family).quick, None);
        game.frame.last_device = input::Device::Gamepad;
        let button = |button| {
            let names = vec![button];
            Some(Tag::Buttons(family, Buttons { names, hold: false }))
        };
        assert_eq!(shown(&game, 40), button(PadButton::LeftBumper));
        // The third place's quick key has no button, and the last ability is
        // not on the wheel.
        assert_eq!(shown(&game, 30), Some(Tag::Number(3)));
        assert_eq!(shown(&game, 50), None);
        assert_eq!(way_in(&game, family).quick, button(PadButton::RightStick));
    }

    /// The controls of the tests below, and the edit mode with the fourth place
    /// lit, whose quick key is on X.
    fn changing() -> (Profile, WheelEdit) {
        let mut pad = Profile::default();
        for (button, action) in [
            (PadButton::West, slot(3)),
            (PadButton::East, Action::Dodge),
            (PadButton::South, Action::Jump),
            (PadButton::RightTrigger, Action::Attack),
            (PadButton::North, slot(0)),
        ] {
            pad.binds.insert(tap(button), action);
        }
        let mut edit = opened(14);
        walk(&mut edit, 4);
        let options = true;
        edit.step(&Hands { options, ..idle() }, &mut pad, CombatStyle::Action);
        assert_eq!(edit.wheel.lit, Some(3));
        (pad, edit)
    }

    /// The player presses a button for the lit place's quick key, or holds it
    /// down for longer.
    fn gives(edit: &mut WheelEdit, press: Binding, long: bool) {
        let caught = Some(Caught { press, long });
        assert_eq!(step(edit, Hands { caught, ..idle() }), None);
    }

    fn press(edit: &mut WheelEdit, button: Binding) {
        gives(edit, button, false);
    }

    fn answer(edit: &mut WheelEdit, hands: Hands) {
        assert_eq!(step(edit, hands), None);
        assert_eq!(edit.now(), Some(Editing::Buttons));
    }

    #[test]
    fn a_free_button_goes_to_the_quick_key_at_once() {
        let (_, mut edit) = changing();
        let bumper = tap(PadButton::LeftBumper);
        press(&mut edit, bumper.clone());
        assert_eq!(edit.now(), Some(Editing::Buttons));
        assert_eq!(edit.draft.binds.get(&bumper), Some(&slot(3)));
        assert!(!edit.draft.binds.contains_key(&tap(PadButton::West)));
        assert_eq!(edit.note(true), "Quick Key 4 is on LB now.");
        // The same button again changes nothing.
        press(&mut edit, bumper.clone());
        assert_eq!(edit.note(true), "Quick Key 4 is on LB already.");
        // The fifth quick key has no button. It gets the one of the fourth,
        // which then has none.
        edit.walk(1);
        press(&mut edit, bumper.clone());
        assert_eq!(edit.now(), Some(Editing::Buttons));
        assert_eq!(edit.draft.binds.get(&bumper), Some(&slot(4)));
        assert!(!edit.draft.has_action(slot(3)));
        assert_eq!(
            edit.note(true),
            "Quick Key 5 is on LB now. Quick Key 4 has no button now."
        );
        // The places after the twelfth have no quick key.
        edit.walk(8);
        assert_eq!(edit.wheel.lit, Some(12));
        let before = edit.draft.binds.len();
        press(&mut edit, tap(PadButton::DPadDown));
        assert_eq!(edit.draft.binds.len(), before);
    }

    #[test]
    fn a_saves_the_new_buttons_and_b_throws_them_away() {
        let (accept, back, start, options) = (true, true, true, true);
        let bumper = tap(PadButton::LeftBumper);
        let style = CombatStyle::Action;
        let (mut pad, mut edit) = changing();
        let before = pad.binds.clone();
        for hands in [Hands { back, ..idle() }, Hands { start, ..idle() }] {
            press(&mut edit, bumper.clone());
            // The places show the new button before it is saved.
            let family = Family::SteamDeck;
            let shown = |pad: &Profile| tag(Some((pad, family)), 3);
            assert_ne!(shown(edit.draft().unwrap()), shown(&pad));
            let end = edit.step(&hands, &mut pad, style);
            assert_eq!(end, hands.start.then_some(End::Cancel));
            assert_eq!(pad.binds, before);
            assert!(!edit.rebound);
            if hands.back {
                assert!(matches!(edit.now(), Some(Editing::Order { .. })));
                assert!(edit.draft().is_none());
                // The next time begins with the saved buttons.
                edit.step(&Hands { options, ..idle() }, &mut pad, style);
                assert_eq!(edit.draft().unwrap().binds, before);
            }
        }
        let (mut pad, mut edit) = changing();
        press(&mut edit, bumper.clone());
        edit.step(&Hands { accept, ..idle() }, &mut pad, style);
        assert!(matches!(edit.now(), Some(Editing::Order { .. })));
        assert!(std::mem::take(&mut edit.rebound));
        assert_eq!(pad.binds.get(&bumper), Some(&slot(3)));
        assert_eq!(edit.note(true), "The buttons are saved.");
        // Without a change there is nothing to save.
        edit.step(&Hands { options, ..idle() }, &mut pad, style);
        edit.step(&Hands { accept, ..idle() }, &mut pad, style);
        assert!(!edit.rebound);
        assert_ne!(edit.note(true), "The buttons are saved.");
        // The order that the player does not save takes no button back.
        let end = edit.step(&Hands { back, ..idle() }, &mut pad, style);
        assert_eq!(end, Some(End::Cancel));
        assert_eq!(pad.binds.get(&bumper), Some(&slot(3)));
    }

    #[test]
    fn a_button_in_use_brings_up_a_question_first() {
        let (accept, second, back) = (true, true, true);
        let shows = tap(PadButton::DPadDown);
        let x = tap(PadButton::West);
        let free = false;
        let begin = || {
            let mut edit = changing().1;
            edit.draft.binds.insert(shows.clone(), Action::Jump);
            edit
        };
        // Nothing changes until the player answers, and not with B. A longer
        // press brings up the same question.
        let mut edit = begin();
        for long in [false, true] {
            gives(&mut edit, shows.clone(), long);
            assert_eq!(edit.now(), Some(Editing::Asks { free, hold: true }));
            let question = edit.question(PadSymbols::default()).unwrap();
            assert_eq!(question.title, "D-pad down is already in use");
            assert_eq!(question.text, "D-pad down is the button for Jump.");
            let answers: Vec<&str> = question.answers.iter().map(|a| &*a.1).collect();
            assert_eq!(
                answers,
                [
                    "Swap the buttons. Jump gets X.",
                    "Hold D-pad down for Quick Key 4. A tap stays Jump.",
                    "Cancel"
                ]
            );
            answer(&mut edit, Hands { back, ..idle() });
            assert_eq!(edit.draft.binds[&shows], Action::Jump);
            assert_eq!(edit.draft.binds[&x], slot(3));
        }
        // A swaps the two.
        press(&mut edit, shows.clone());
        answer(&mut edit, Hands { accept, ..idle() });
        assert_eq!(edit.draft.binds[&shows], slot(3));
        assert_eq!(edit.draft.binds[&x], Action::Jump);
        assert_eq!(
            edit.note(true),
            "Quick Key 4 is on D-pad down now. Jump is on X now."
        );
        // X leaves the tap as it is.
        let mut edit = begin();
        press(&mut edit, shows.clone());
        answer(&mut edit, Hands { second, ..idle() });
        assert_eq!(edit.draft.binds[&shows], Action::Jump);
        assert_eq!(edit.draft.binds[&shows.held().unwrap()], slot(3));
        assert!(!edit.draft.binds.contains_key(&x));
        assert_eq!(
            edit.note(true),
            "Quick Key 4 is on a hold of D-pad down now."
        );
        // Two quick keys that both have a button swap, so this asks too.
        let mut edit = begin();
        press(&mut edit, tap(PadButton::North));
        let question = edit.question(PadSymbols::default()).unwrap();
        assert_eq!(
            question.answers[0].1,
            "Swap the buttons. Quick Key 1 gets X."
        );
    }

    #[test]
    fn a_longer_press_of_a_free_button_can_be_a_hold() {
        let (accept, second) = (true, true);
        let bumper = tap(PadButton::LeftBumper);
        let hold = bumper.held().unwrap();
        for (hands, given, other) in [
            (Hands { accept, ..idle() }, &bumper, &hold),
            (Hands { second, ..idle() }, &hold, &bumper),
        ] {
            let (_, mut edit) = changing();
            gives(&mut edit, bumper.clone(), true);
            let free = true;
            assert_eq!(edit.now(), Some(Editing::Asks { free, hold: true }));
            let question = edit.question(PadSymbols::default()).unwrap();
            assert_eq!(question.title, "Hold or press?");
            assert_eq!(question.answers[0].1, "Press LB for Quick Key 4.");
            assert_eq!(question.answers[1].1, "Hold LB for Quick Key 4.");
            answer(&mut edit, hands.clone());
            assert_eq!(edit.draft.binds.get(given), Some(&slot(3)));
            assert!(!edit.draft.binds.contains_key(other));
            // The same button can change from one to the other.
            gives(&mut edit, bumper.clone(), true);
            answer(&mut edit, hands);
            assert_eq!(edit.draft.binds.get(given), Some(&slot(3)));
            assert!(!edit.draft.binds.contains_key(other));
        }
    }

    #[test]
    fn a_question_offers_a_hold_only_where_there_is_room_for_one() {
        let (accept, second) = (true, true);
        let no_hold = Some(Editing::Asks {
            free: false,
            hold: false,
        });
        // An attack starts with the press of its button.
        let (_, mut edit) = changing();
        let attacks = tap(PadButton::RightTrigger);
        press(&mut edit, attacks.clone());
        assert_eq!(edit.now(), no_hold);
        let question = edit.question(PadSymbols::default()).unwrap();
        assert!(question.answers[1].0.is_none());
        assert!(question.answers[1].1.contains("Attack starts at the press"));
        assert_eq!(step(&mut edit, Hands { second, ..idle() }), None);
        assert_eq!(edit.now(), no_hold);
        answer(&mut edit, Hands { accept, ..idle() });
        assert_eq!(edit.draft.binds[&attacks], slot(3));
        // The ring of windows has the hold of this one.
        let (_, mut edit) = changing();
        let bumper = tap(PadButton::LeftBumper);
        let binds = &mut edit.draft.binds;
        binds.insert(bumper.clone(), Action::Interact);
        binds.insert(bumper.held().unwrap(), Action::WindowRing);
        press(&mut edit, bumper);
        assert_eq!(edit.now(), no_hold);
        let question = edit.question(PadSymbols::default()).unwrap();
        assert!(
            question.answers[1]
                .1
                .ends_with("the button for Window Ring.")
        );
    }

    #[test]
    fn a_and_b_do_not_get_to_another_quick_key_by_a_swap() {
        // In the standard controls a quick key can be on one of them.
        for own in [PadButton::South, PadButton::East] {
            let (_, mut edit) = changing();
            edit.draft.binds.remove(&tap(PadButton::West));
            edit.draft.binds.insert(tap(own), slot(3));
            press(&mut edit, tap(PadButton::North));
            let question = edit.question(PadSymbols::default()).unwrap();
            assert_eq!(question.text, "Y is the button for Quick Key 1.");
            assert_eq!(
                question.answers[0].1,
                "Take Y. Quick Key 1 loses it, because a quick key cannot have A or B by itself."
            );
            let accept = true;
            answer(&mut edit, Hands { accept, ..idle() });
            assert_eq!(edit.draft.binds[&tap(PadButton::North)], slot(3));
            assert!(!edit.draft.binds.contains_key(&tap(own)));
        }
    }

    /// The game's menus with one gamepad.
    struct Sim {
        app: App,
        pad: Entity,
    }

    impl Sim {
        fn new() -> Self {
            let mut app = App::new();
            let mut game = openhero_state::new_game(false);
            game.flash_hud = true;
            game.menu.gameplay.ability_wheel = true;
            app.insert_resource(game)
                .init_resource::<ButtonInput<KeyCode>>()
                .init_resource::<ButtonInput<MouseButton>>()
                .init_resource::<AccumulatedMouseMotion>()
                .init_resource::<bevy::input::mouse::AccumulatedMouseScroll>()
                .init_resource::<UiScale>()
                .init_resource::<Time<Real>>()
                .add_plugins(super::super::MenuFocusPlugin);
            app.world_mut().spawn((Window::default(), PrimaryWindow));
            let pad = app.world_mut().spawn(Gamepad::default()).id();
            Self { app, pad }
        }

        fn game(&self) -> &crate::Game {
            self.app.world().resource()
        }

        fn is_open(&self) -> bool {
            let open = self.app.world().resource::<WheelEdit>().now().is_some();
            let windows = self.app.world().resource::<MenuWindows>();
            assert_eq!(windows.is_open(WHEEL_EDIT_ID), open);
            assert_eq!(self.game().wheel_places.editing, open);
            open
        }

        /// The right stick is clicked in the open wheel.
        fn ask(&mut self) {
            let mut game = self.app.world_mut().resource_mut::<crate::Game>();
            game.wheel_places.edit_asked = true;
            self.app.update();
        }

        /// A button goes down or up, and one frame runs.
        fn button(&mut self, button: GamepadButton, down: bool) {
            let mut pad = self.app.world_mut().get_mut::<Gamepad>(self.pad).unwrap();
            let buttons = pad.digital_mut();
            buttons.clear();
            if down {
                buttons.press(button);
            } else {
                buttons.release(button);
            }
            self.app.update();
            let mut pad = self.app.world_mut().get_mut::<Gamepad>(self.pad).unwrap();
            pad.digital_mut().clear();
        }

        fn press(&mut self, button: GamepadButton) {
            self.button(button, true);
            self.button(button, false);
        }

        fn now(&self) -> Option<Editing> {
            self.app.world().resource::<WheelEdit>().now()
        }
    }

    #[test]
    fn a_keeps_the_new_order_and_b_does_not() {
        use GamepadButton as B;
        let mut sim = Sim::new();
        let before = ability_wheel::places(sim.game()).1;
        let mut swapped = before.clone();
        swapped.swap(0, 1);
        for (end, kept) in [(B::East, &before), (B::South, &swapped)] {
            sim.ask();
            assert!(sim.is_open());
            // The first step lights the first place.
            for button in [B::DPadRight, B::West, B::DPadRight, B::West] {
                sim.press(button);
                assert!(sim.is_open(), "{button:?}");
            }
            sim.press(end);
            assert!(!sim.is_open());
            assert_eq!(ability_wheel::places(sim.game()).1, *kept);
        }
        assert_eq!(sim.game().wheel_places.layout, swapped);
    }

    #[test]
    fn y_changes_buttons_and_only_a_saves_them() {
        use GamepadButton as B;
        let mut sim = Sim::new();
        let on = |pad: &Profile, style| {
            let action = quick_key_action(0, style).unwrap();
            let all = pad.binds.iter().filter(|(_, a)| **a == action);
            all.map(|(b, _)| b.source.clone()).collect::<Vec<_>>()
        };
        let saved = |sim: &Sim| on(&sim.game().mapper.profiles[PAD], sim.game().style);
        let draft = |sim: &Sim| {
            let edit = sim.app.world().resource::<WheelEdit>();
            on(edit.draft().unwrap(), sim.game().style)
        };
        {
            let mut game = sim.app.world_mut().resource_mut::<crate::Game>();
            let pad = &mut game.mapper.profiles[PAD];
            pad.binds.clear();
            // Other buttons can be pressed with LB held.
            pad.chord_triggers = Modifiers::LB;
        }
        let open_buttons = |sim: &mut Sim| {
            sim.ask();
            for button in [B::DPadRight, B::North] {
                sim.press(button);
            }
            assert_eq!(sim.now(), Some(Editing::Buttons));
        };
        open_buttons(&mut sim);
        // Every button except A, B and Start can be the one for the quick key.
        // The D-pad lights no other place.
        let none = saved(&sim);
        assert!(none.is_empty());
        for (button, name) in [
            (B::DPadRight, PadButton::DPadRight),
            (B::West, PadButton::West),
            (B::North, PadButton::North),
            (B::Select, PadButton::Select),
            (B::RightThumb, PadButton::RightStick),
            (B::LeftTrigger, PadButton::LeftBumper),
        ] {
            sim.press(button);
            assert_eq!(sim.now(), Some(Editing::Buttons), "{button:?}");
            assert_eq!(draft(&sim), [Source::Pad(name)]);
            assert_eq!(saved(&sim), none);
        }
        // B goes back to the order without the new button, and A with it.
        for (button, kept) in [
            (B::East, &none[..]),
            (B::South, &[Source::Pad(PadButton::LeftBumper)]),
        ] {
            sim.press(B::LeftTrigger);
            sim.press(button);
            assert!(matches!(sim.now(), Some(Editing::Order { .. })));
            assert!(sim.is_open());
            assert_eq!(saved(&sim), kept);
            sim.press(B::North);
            assert_eq!(draft(&sim), kept);
        }
        // Start leaves the edit mode with nothing more saved.
        sim.press(B::West);
        sim.press(B::Start);
        assert!(!sim.is_open());
        assert_eq!(saved(&sim), [Source::Pad(PadButton::LeftBumper)]);
        assert!(sim.game().wheel_places.layout.is_empty());
        // It begins with the order again.
        sim.ask();
        assert!(matches!(sim.now(), Some(Editing::Order { .. })));
        sim.press(B::Start);
        assert!(!sim.is_open());
    }

    #[test]
    fn a_and_b_go_to_a_quick_key_with_a_bumper() {
        use GamepadButton as B;
        for (button, name) in [(B::South, PadButton::South), (B::East, PadButton::East)] {
            let mut sim = Sim::new();
            let mut game = sim.app.world_mut().resource_mut::<crate::Game>();
            let pad = &mut game.mapper.profiles[PAD];
            pad.binds.clear();
            pad.chord_triggers = Modifiers::LB;
            sim.ask();
            for button in [B::DPadRight, B::North] {
                sim.press(button);
            }
            sim.button(B::LeftTrigger, true);
            sim.press(button);
            sim.button(B::LeftTrigger, false);
            assert_eq!(sim.now(), Some(Editing::Buttons), "{button:?}");
            sim.press(B::South);
            let game = sim.game();
            let action = quick_key_action(0, game.style).unwrap();
            let chord = Binding {
                when: Modifiers::LB,
                ..tap(name)
            };
            let binds = &game.mapper.profiles[PAD].binds;
            assert_eq!(binds.get(&chord), Some(&action));
            assert_eq!(binds.len(), 1);
        }
    }

    #[test]
    fn a_button_held_down_for_longer_asks_for_a_hold() {
        use GamepadButton as B;
        let mut sim = Sim::new();
        let mut game = sim.app.world_mut().resource_mut::<crate::Game>();
        let pad = &mut game.mapper.profiles[PAD];
        pad.binds.clear();
        pad.chord_triggers = Modifiers::NONE;
        sim.ask();
        for button in [B::DPadRight, B::North] {
            sim.press(button);
        }
        let step = std::time::Duration::from_millis(100);
        sim.button(B::RightTrigger, true);
        let mut frames = 0;
        while sim.now() == Some(Editing::Buttons) && frames < 20 {
            let mut time = sim.app.world_mut().resource_mut::<Time<Real>>();
            time.advance_by(step);
            sim.app.update();
            frames += 1;
        }
        let asks = Some(Editing::Asks {
            free: true,
            hold: true,
        });
        assert_eq!((sim.now(), frames), (asks, 5));
        // Letting go answers nothing, and X takes the hold.
        sim.button(B::RightTrigger, false);
        assert_eq!(sim.now(), asks);
        sim.press(B::West);
        assert_eq!(sim.now(), Some(Editing::Buttons));
        sim.press(B::South);
        let game = sim.game();
        let pad = &game.mapper.profiles[PAD];
        let action = quick_key_action(0, game.style).unwrap();
        let hold = tap(PadButton::RightBumper).held().unwrap();
        assert_eq!(pad.binds.get(&hold), Some(&action));
        assert_eq!(pad.binds.len(), 1);
    }

    #[test]
    fn the_edit_mode_needs_the_wheel() {
        let mut sim = Sim::new();
        let mut game = sim.app.world_mut().resource_mut::<crate::Game>();
        game.menu.gameplay.ability_wheel = false;
        sim.ask();
        assert!(!sim.is_open());
        assert!(!sim.game().wheel_places.edit_asked);
    }
}
