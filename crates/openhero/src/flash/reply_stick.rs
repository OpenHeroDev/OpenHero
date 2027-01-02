//! Choosing a reply with the left stick. A glowing dot rests in the middle of
//! the reply wheel and goes where the stick is pushed, the reply it points at
//! lights up, and A takes it (`viewer_talk::talk_input`). The dot is gold. It
//! turns blue on a reply that gives light side points and red on one that gives
//! dark side points. SWTOR's wheel can show the sign of that side in its middle.
//! The dot fades to a glow around the sign while it rests there.
//!
//! SWTOR's movie draws the wheel, so the HUD says where the replies are
//! ([`flash_hud::ReplyPlaces`]). They stand close together beside the wheel, on
//! a Steam Deck three lines within 65 pixels, so the stick points at the near
//! end of each. In a list of replies, which has no wheel, the dot slides along
//! the list.
//!
//! SWTOR lights the piece of the wheel that the mouse is on. The HUD has only one
//! mouse, which the gamepad has while it is used ([`Put`]). It stays on the reply
//! that is lit, so the wheel always shows which reply A takes. On a light or dark
//! side reply the HUD gives that piece the dot's colour
//! (`FlashHud::dress_replies`).

use bevy::input::gamepad::Gamepad;
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use bevy::window::PrimaryWindow;
use fmt_swtor::cnv::ForceReward;
use viewer::talk::Walk;
use viewer_hud::TalkScene;

use super::reply_ball::{self, ReplyBall};
use super::{Overlay, ui_theme};
use crate::menu_focus::{DeviceSwitch, MenuDevice, RealMouse};

/// How far the stick has to be pushed to point at something.
const AIMS: f32 = 0.5;
/// How many replies of a list a second the dot goes past with the stick at its
/// end, and how quickly it settles on one when the stick is let go.
const SLIDE: f32 = 5.0;
const SETTLE: f32 = 9.0;
/// The dot without its glow, in pixels at 720p.
const DOT: f32 = 18.0;
/// How quickly the dot follows the stick. It has some weight.
const FOLLOW: f32 = 13.0;
/// How far the dot leans from the stick's way to the reply that is lit.
const LEAN: f32 = 0.3;
/// How much nearer another reply has to be before it is lit instead.
const HOLD: f32 = 0.05;
/// How many seconds the HUD has to say where the replies are. They take a moment
/// to come up. After that the stick goes from reply to reply without their places.
const COME_UP: f32 = 1.0;
/// How quickly the colour changes from one reply to the next, and how quickly the
/// dot fades.
const TINT: f32 = 14.0;
/// Above the HUD and below the pause menu.
const LAYER: i32 = 6;

/// The side that the lit reply gives points for. The game's files say it on the
/// reply itself, and the points for picking it come from the same entry
/// (`swtor_world::story::apply_node`). Where it stands on the wheel does not
/// matter.
fn side_of(walk: &Walk, class: &str, female: bool, lit: Option<usize>) -> ForceReward {
    lit.and_then(|i| Some(walk.options_for(class, female).get(i)?.force_reward))
        .unwrap_or_default()
}

/// The colour of the dot. The lit piece of SWTOR's wheel has the same one.
fn color_of(side: ForceReward) -> LinearRgba {
    match side {
        ForceReward::None => ui_theme::TEXT_HEADER_GOLD,
        ForceReward::LightSide => ui_theme::LIGHT_SIDE,
        ForceReward::DarkSide => ui_theme::DARK_SIDE,
    }
    .to_linear()
}

/// The colour on its way from `now` to `wanted`. It arrives, so that nothing has
/// to be drawn anew after that.
fn tinted(now: LinearRgba, wanted: LinearRgba, seconds: f32) -> LinearRgba {
    let next = now.mix(&wanted, 1.0 - (-TINT * seconds).exp());
    let left = (next.to_vec3() - wanted.to_vec3()).abs().max_element();
    if left < 0.004 { wanted } else { next }
}

/// How far the dot has faded after `seconds` more. It makes room for a sign in the
/// middle of the wheel, and is whole again when the stick is pushed out. `dot` is
/// its way from the middle, 1 at the end.
fn faded(now: f32, sign: ForceReward, dot: Vec2, seconds: f32) -> f32 {
    let wanted = if sign == ForceReward::None {
        0.0
    } else {
        let out = ((dot.length() - 0.2) / 0.55).clamp(0.0, 1.0);
        1.0 - out * out * (3.0 - 2.0 * out)
    };
    let next = now.lerp(wanted, 1.0 - (-TINT * seconds).exp());
    if (next - wanted).abs() < 0.004 {
        wanted
    } else {
        next
    }
}

/// Where the replies are, in parts of the screen.
#[derive(Debug, Clone, PartialEq)]
struct Places {
    /// The wheel's middle and how far the dot goes from it, in screen pixels.
    wheel: Option<(Vec2, f32)>,
    replies: Vec<Rect>,
    /// The side whose sign is in the middle of the wheel.
    sign: ForceReward,
}

impl Places {
    /// `scale` turns the HUD's pixels into the screen's.
    fn new(hud: &flash_hud::ReplyPlaces, scale: Vec2) -> Self {
        let point = |x: f64, y: f64| Vec2::new(x as f32, y as f32) * scale;
        let replies: Vec<Rect> = hud
            .replies
            .iter()
            .map(|[left, top, right, bottom]| {
                Rect::from_corners(point(*left, *top), point(*right, *bottom))
            })
            .collect();
        let wheel = hud
            .wheel
            .map(|([x, y], radius)| {
                let middle = point(x, y);
                // The dot stays between the middle and the replies.
                let room = replies
                    .iter()
                    .map(|reply| (near_end(middle, reply) - middle).length() * 0.8)
                    .fold(radius as f32 * scale.y * 0.72, f32::min);
                (middle, room)
            })
            .filter(|(middle, _)| told_apart(*middle, &replies));
        Self {
            wheel,
            replies,
            sign: match hud.sign {
                Some(flash_hud::SideSign::Light) => ForceReward::LightSide,
                Some(flash_hud::SideSign::Dark) => ForceReward::DarkSide,
                None => ForceReward::None,
            },
        }
    }
}

/// The end of a reply's text that is nearest to the wheel's middle.
fn near_end(middle: Vec2, reply: &Rect) -> Vec2 {
    Vec2::new(middle.x.clamp(reply.min.x, reply.max.x), reply.center().y)
}

fn way_to(middle: Vec2, reply: &Rect) -> Vec2 {
    (near_end(middle, reply) - middle).normalize_or_zero()
}

/// Whether the replies lie in different directions from `middle`, so that a
/// stick can point at each of them.
fn told_apart(middle: Vec2, replies: &[Rect]) -> bool {
    /// The cosine of 15 degrees.
    const CLOSE: f32 = 0.966;
    replies.iter().enumerate().all(|(i, a)| {
        way_to(middle, a) != Vec2::ZERO
            && replies[i + 1..]
                .iter()
                .all(|b| way_to(middle, a).dot(way_to(middle, b)) < CLOSE)
    })
}

/// The reply the stick points at from the middle of the wheel. `stick` is up
/// for a positive y, as gamepads have it. The one that is `lit` stays so until
/// another is clearly nearer.
fn pointed_at(stick: Vec2, middle: Vec2, replies: &[Rect], lit: Option<usize>) -> Option<usize> {
    if stick.length() < AIMS {
        return None;
    }
    let way = Vec2::new(stick.x, -stick.y).normalize();
    replies
        .iter()
        .map(|reply| way_to(middle, reply).dot(way))
        .enumerate()
        // Straight away from every reply is at none of them.
        .filter(|(_, near)| *near > 0.2)
        .map(|(i, near)| (i, near + if lit == Some(i) { HOLD } else { 0.0 }))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// The stick, which counts as let go inside the player's dead zone. A worn stick
/// never comes to rest at its middle. Outside of the zone it stays as it is, so a
/// large dead zone makes no reply harder to reach.
fn without_drift(stick: Vec2, dead_zone: f32) -> Vec2 {
    if stick.length() <= dead_zone {
        Vec2::ZERO
    } else {
        stick
    }
}

/// Where the dot goes for this stick, from the wheel's middle with 1 at the end
/// of its way. It leaves the middle at the edge of the dead zone, and leans to
/// the reply that is lit.
fn goes_to(stick: Vec2, dead_zone: f32, lit: Option<Vec2>) -> Vec2 {
    let (x, y) = input::radial_dead_zone(stick.x, stick.y, dead_zone);
    let goes = Vec2::new(x, -y);
    match lit {
        Some(way) => goes.lerp(way * goes.length(), LEAN),
        None => goes,
    }
}

/// Where the dot is along a list of `count` replies: 0 is the first of them.
/// It goes with the stick, faster the further that is pushed, and settles on the
/// nearest reply when it is let go.
fn slide(at: f32, stick: Vec2, count: usize, seconds: f32) -> f32 {
    let last = count.saturating_sub(1) as f32;
    let push = if stick.y.abs() > 0.2 { -stick.y } else { 0.0 };
    let next = if push == 0.0 {
        at + (at.round() - at) * (1.0 - (-SETTLE * seconds).exp())
    } else {
        at + push * push.abs() * SLIDE * seconds
    };
    next.clamp(0.0, last)
}

/// Where the gamepad has put the HUD's mouse.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Put {
    /// On the lit reply, in the HUD's pixels. It is off the HUD without one.
    on: Option<Vec2>,
    /// Where the HUD had heard of the real mouse then.
    real: Option<(f64, f64)>,
}

impl Put {
    /// Whether the HUD's mouse is still where it has to be. The real one takes it
    /// away when it is bumped or hidden.
    fn holds(&self, on: Option<Vec2>, real: Option<(f64, f64)>) -> bool {
        let same_place = match (self.on, on) {
            // The replies go on moving by hundredths of a pixel for a while.
            (Some(was), Some(is)) => was.distance(is) <= 1.0,
            (None, None) => true,
            _ => false,
        };
        same_place && self.real == real
    }
}

/// Gives the HUD's mouse back to the real one.
fn give_back(put: &mut Option<Put>, overlay: &mut Overlay) {
    // After a move or a press the HUD has the real mouse's place already.
    if let Some(put) = put.take()
        && put.real == overlay.cursor
        && !overlay.held
    {
        overlay.thread.mouse(flash_hud::Mouse::Leave);
        // It is sent again, if there is one.
        overlay.cursor = None;
    }
}

#[derive(Default)]
pub(super) struct Stick {
    /// The dot's place along a list, once a gamepad was used in it.
    slide: Option<f32>,
    /// The dot's way from the wheel's middle, 1 at the rim.
    dot: Vec2,
    /// The colour it has now, once it was shown.
    color: Option<LinearRgba>,
    /// How far it has faded, from 0 to 1.
    faded: f32,
    /// Where the HUD's mouse is, while the gamepad has it.
    put: Option<Put>,
    /// For how many seconds there have been replies without a place.
    unseen: f32,
    /// A gamepad was used in this conversation, so the dot shows.
    used: bool,
    /// What the player used last. This is followed all the time, also outside of
    /// conversations.
    device: DeviceSwitch,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Dot,
    /// What is lit, in words, while the replies cannot be found.
    Words,
}

/// Lights the reply the stick points at and shows it. Before the game reads its
/// input, so that A takes what is lit in the same frame.
#[allow(clippy::too_many_arguments)]
pub(super) fn update(
    mut commands: Commands,
    time: Res<Time<Real>>,
    mut overlay: ResMut<Overlay>,
    mut game: ResMut<crate::Game>,
    pads: Query<&Gamepad>,
    mouse: RealMouse,
    windows: Query<&Window, With<PrimaryWindow>>,
    ui_scale: Res<UiScale>,
    font: Option<Res<super::GameUiFont>>,
    mut balls: ResMut<Assets<ReplyBall>>,
    mut parts: Query<(
        &Part,
        &mut Node,
        &mut Visibility,
        Option<&MaterialNode<ReplyBall>>,
    )>,
    mut words: Query<&mut Text, With<Part>>,
    mut stick: Local<Stick>,
) {
    let dead_zone = game.mapper.profiles[input::options::PAD].dead_zone;
    let raw = pads
        .iter()
        .map(Gamepad::left_stick)
        .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
        .unwrap_or_default();
    let pushed = without_drift(raw, dead_zone);
    let pressed = |pad: &Gamepad| pad.digital().get_just_pressed().next().is_some();
    stick.device.step(
        mouse.moved(),
        mouse.clicked(),
        pushed.length() > 0.25 || pads.iter().any(pressed),
        time.delta_secs().min(0.25),
    );
    let up = overlay.shown
        && !game.menu.open
        && !overlay.windows.is_open(super::game_windows::ESCAPE_ID);
    let asked = up
        .then(|| game.talk.as_mut().filter(|t| t.wheel_visible()))
        .flatten();
    let (Some(talk), Ok(window)) = (asked, windows.single()) else {
        give_back(&mut stick.put, &mut overlay);
        stick.used &= game.talk.is_some();
        stick.dot = Vec2::ZERO;
        stick.slide = None;
        stick.color = None;
        stick.faded = 0.0;
        stick.unseen = 0.0;
        for (_, _, mut shown, _) in &mut parts {
            shown.set_if_neq(Visibility::Hidden);
        }
        return;
    };

    let by_pad = stick.device.device == MenuDevice::Pad;
    if !by_pad {
        // A reply lit by the gamepad would stay A's choice while the wheel shows
        // the one that the mouse is on.
        talk.lit_at = None;
        stick.slide = None;
    }
    let size = Vec2::new(window.width().max(1.0), window.height().max(1.0));
    let hud = Vec2::new(overlay.size.0.max(1) as f32, overlay.size.1.max(1) as f32);
    let places = overlay
        .thread
        .reply_places()
        .map(|p| Places::new(&p, size / hud));
    let wheel = places.as_ref().and_then(|p| p.wheel);
    stick.unseen = match places {
        Some(_) => 0.0,
        None => stick.unseen + time.delta_secs(),
    };
    let not_found = stick.unseen > COME_UP;

    let before = talk.lit();
    match (&places, wheel) {
        (Some(places), Some((middle, _))) => {
            if let Some(reply) = pointed_at(pushed, middle, &places.replies, before) {
                talk.light(reply);
            }
        }
        (None, _) if !not_found => {}
        _ => {
            let count = talk.scene().choices.len();
            if stick.slide.is_some() || before.is_some() || pushed.y.abs() > 0.3 {
                // The first push begins between the replies, so that up and
                // down both lead to one.
                let at = stick.slide.unwrap_or(match before {
                    Some(lit) => lit as f32,
                    None => (count.saturating_sub(1)) as f32 / 2.0,
                });
                // The D-pad can have lit another one meanwhile.
                let at = match before {
                    Some(lit) if pushed.length() < 0.2 && at.round() as usize != lit => lit as f32,
                    _ => at,
                };
                let at = slide(at, pushed, count, time.delta_secs());
                stick.slide = Some(at);
                if count > 0 && before != Some(at.round() as usize) {
                    talk.light(at.round() as usize);
                }
            }
        }
    }
    let lit = talk.lit();
    stick.used |= lit.is_some() || pushed.length() > 0.25;
    // A button on SWTOR's wheel makes this sound itself when the mouse comes onto
    // it. A row of the list does not.
    if lit != before && lit.is_some() && wheel.is_none() {
        crate::ui_sound::request("play_gui_interface_rollover");
    }
    // SWTOR lights the piece of the wheel that the mouse is on.
    let place = lit.and_then(|i| places.as_ref()?.replies.get(i));
    let on = place.map(|place| place.center() * hud / size);
    let real = overlay.cursor;
    if !by_pad {
        give_back(&mut stick.put, &mut overlay);
    } else if !overlay.held && !stick.put.is_some_and(|put| put.holds(on, real)) {
        overlay.thread.mouse(match on {
            Some(at) => flash_hud::Mouse::Move {
                x: f64::from(at.x),
                y: f64::from(at.y),
            },
            None => flash_hud::Mouse::Leave,
        });
        stick.put = Some(Put { on, real });
    }
    let way = wheel
        .zip(place)
        .map(|((middle, _), place)| way_to(middle, place));
    let follow = 1.0 - (-FOLLOW * time.delta_secs()).exp();
    stick.dot = stick.dot.lerp(goes_to(raw, dead_zone, way), follow);
    let sign = places.as_ref().map_or(ForceReward::None, |p| p.sign);
    let side = match lit {
        Some(_) => side_of(&talk.walk, &talk.class, talk.female, lit),
        // The real mouse can be on a reply.
        None => sign,
    };
    let color = stick.color.map_or(color_of(side), |now| {
        tinted(now, color_of(side), time.delta_secs())
    });
    let faded = faded(stick.faded, sign, stick.dot, time.delta_secs());
    let changed = (stick.color, stick.faded) != (Some(color), faded);
    (stick.color, stick.faded) = (Some(color), faded);

    let ui = ui_scale.0.max(0.1);
    let unit = size.y / 720.0;
    let line = lit.map(|_| {
        let scene = talk.scene();
        lit.and_then(|i| scene.choices.get(i).cloned())
            .unwrap_or_default()
    });
    if parts.is_empty() {
        let font = font.as_deref().and_then(|f| f.0.as_ref());
        spawn(&mut commands, font, balls.add(ReplyBall::new(color, faded)));
        return;
    }
    let px = |n: f32| Val::Px(n / ui);
    for (part, mut node, mut shown, ball) in &mut parts {
        if changed && let Some(mut ball) = ball.and_then(|ball| balls.get_mut(&ball.0)) {
            *ball = ReplyBall::new(color, faded);
        }
        let at = match part {
            // It rests in the middle of the wheel from the start, so that the
            // player sees what the stick moves.
            Part::Dot => wheel
                .filter(|_| stick.used || pads.iter().next().is_some())
                .map(|(middle, radius)| middle + stick.dot * radius)
                .or_else(|| beside_the_list(places.as_ref()?, stick.slide?, unit))
                .map(|at| with_glow(at, unit)),
            Part::Words => (lit.is_some() && not_found).then(|| {
                Rect::from_center_size(
                    Vec2::new(size.x / 2.0, size.y * 0.72),
                    Vec2::new(size.x * 0.5, 30.0 * unit),
                )
            }),
        };
        let Some(at) = at else {
            shown.set_if_neq(Visibility::Hidden);
            continue;
        };
        shown.set_if_neq(Visibility::Visible);
        let want = Node {
            left: px(at.min.x),
            top: px(at.min.y),
            width: px(at.width()),
            height: px(at.height()),
            ..node.clone()
        };
        node.set_if_neq(want);
    }
    if let (Some(line), Ok(mut text)) = (line, words.single_mut())
        && text.0 != line
    {
        text.0 = line;
    }
}

/// The dot's place left of a list, between the replies it is on the way from
/// and to.
fn beside_the_list(places: &Places, at: f32, unit: f32) -> Option<Vec2> {
    let left_of = |i: usize| {
        let reply = places.replies.get(i)?;
        Some(Vec2::new(reply.min.x - DOT * unit, reply.center().y))
    };
    let from = left_of(at.floor() as usize)?;
    let to = left_of(at.ceil() as usize).unwrap_or(from);
    Some(from.lerp(to, at.fract()))
}

/// The node of a dot around `at`. The glow needs more room than the dot.
fn with_glow(at: Vec2, unit: f32) -> Rect {
    Rect::from_center_size(at, Vec2::splat(DOT * reply_ball::REACH * unit))
}

fn spawn(commands: &mut Commands, font: Option<&Handle<Font>>, ball: Handle<ReplyBall>) {
    let base = || Node {
        position_type: PositionType::Absolute,
        ..default()
    };
    commands.spawn((
        Part::Dot,
        base(),
        MaterialNode(ball),
        GlobalZIndex(LAYER + 1),
        Visibility::Hidden,
        FocusPolicy::Pass,
    ));
    commands
        .spawn((
            Part::Words,
            Node {
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..base()
            },
            BackgroundColor(Color::srgba(0.02, 0.05, 0.09, 0.82)),
            GlobalZIndex(LAYER),
            Visibility::Hidden,
            FocusPolicy::Pass,
        ))
        .insert((
            Text::new(""),
            ui_theme::text_font(font, 16.0),
            TextColor(ui_theme::TEXT_PRIMARY),
            TextLayout::justify(Justify::Center),
        ));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reply whose text is around this point.
    fn at(x: f32, y: f32) -> Rect {
        Rect::from_center_size(Vec2::new(x, y), Vec2::new(200.0, 24.0))
    }

    const MIDDLE: Vec2 = Vec2::new(640.0, 650.0);

    #[test]
    fn the_stick_points_at_the_reply_that_lies_its_way() {
        // Two on the right and one on the left, as a wheel has them.
        let replies = [at(850.0, 560.0), at(880.0, 740.0), at(420.0, 650.0)];
        assert!(told_apart(MIDDLE, &replies));
        let pushed = |x: f32, y: f32| pointed_at(Vec2::new(x, y), MIDDLE, &replies, None);
        assert_eq!(pushed(0.7, 0.6), Some(0), "up and right");
        assert_eq!(pushed(0.7, -0.6), Some(1), "down and right");
        assert_eq!(pushed(-1.0, 0.0), Some(2), "left");
        assert_eq!(pushed(0.2, 0.2), None, "hardly pushed");
        assert_eq!(pointed_at(Vec2::X, MIDDLE, &[], None), None);
        // All on the right: nothing lies to the left.
        let right = &replies[..2];
        assert_eq!(pointed_at(-Vec2::X, MIDDLE, right, None), None);
    }

    /// The wheel of a conversation on Tython on a Steam Deck. The places of the
    /// replies and of the wheel were measured in the game.
    fn tython() -> flash_hud::ReplyPlaces {
        flash_hud::ReplyPlaces {
            wheel: Some(([631.5, 734.6], 54.4)),
            replies: vec![
                [687.15, 691.25, 913.95, 710.3],
                [703.15, 729.65, 942.75, 748.7],
                [677.55, 768.85, 825.95, 787.9],
            ],
            sign: None,
        }
    }

    #[test]
    fn swtors_own_wheel_has_a_dot_and_three_ways() {
        let places = Places::new(&tython(), Vec2::ONE);
        let (middle, room) = places.wheel.expect("a wheel");
        // The dot stops short of the texts.
        assert!((30.0..50.0).contains(&room), "{room}");
        let pushed =
            |x: f32, y: f32, lit| pointed_at(Vec2::new(x, y), middle, &places.replies, lit);
        assert_eq!(pushed(0.8, 0.6, None), Some(0), "up and right");
        assert_eq!(pushed(0.0, 1.0, None), Some(0), "up");
        assert_eq!(pushed(1.0, 0.0, None), Some(1), "right");
        assert_eq!(pushed(0.8, -0.6, None), Some(2), "down and right");
        assert_eq!(pushed(0.0, -1.0, None), Some(2), "down");
        assert_eq!(pushed(-1.0, 0.0, None), None, "left");
        // Half way between two of them the lit one stays lit.
        let between = Vec2::from_angle(14.0f32.to_radians());
        assert_eq!(pushed(between.x, between.y, Some(0)), Some(0));
        assert_eq!(pushed(between.x, between.y, Some(1)), Some(1));
    }

    #[test]
    fn a_worn_stick_leaves_the_dot_in_the_middle() {
        let drift = Vec2::new(0.09, -0.11);
        assert_eq!(goes_to(drift, 0.15, None), Vec2::ZERO);
        assert_eq!(goes_to(drift, 0.15, Some(Vec2::X)), Vec2::ZERO);
        assert_eq!(without_drift(drift, 0.15), Vec2::ZERO);
        // It leaves the middle without a jump and still gets to the end.
        assert!(goes_to(Vec2::X * 0.16, 0.15, None).length() < 0.02);
        assert!((goes_to(Vec2::X, 0.15, None).x - 1.0).abs() < 1e-6);
        // Up on the stick is up on the screen.
        assert!(goes_to(Vec2::Y, 0.15, None).y < -0.99);
        // A large dead zone makes no reply harder to reach.
        let places = Places::new(&tython(), Vec2::ONE);
        let (middle, _) = places.wheel.expect("a wheel");
        for dead_zone in [0.0, 0.15, 0.45] {
            let stick = without_drift(Vec2::X * 0.51, dead_zone);
            assert_eq!(
                pointed_at(stick, middle, &places.replies, None),
                Some(1),
                "{dead_zone}"
            );
        }
    }

    /// Three replies with these sides, from the top of the wheel down.
    fn wheel(sides: [ForceReward; 3]) -> Walk {
        use fmt_swtor::cnv::{Conversation, Node};
        let asks = Node {
            id: 1,
            next: vec![2, 3, 4],
            ..Default::default()
        };
        let replies = (2..).zip(sides).map(|(id, force_reward)| Node {
            id,
            player: true,
            line: Some(("str.cnv.test".into(), id as u64)),
            force_reward,
            ..Default::default()
        });
        let conversation = Conversation {
            nodes: std::iter::once(asks).chain(replies).collect(),
            root: vec![1],
            ..Default::default()
        };
        Walk::new(conversation, 1)
    }

    #[test]
    fn the_colour_shows_the_points_that_a_reply_gives() {
        use ForceReward::{DarkSide, LightSide, None as Neither};
        const CLASS: &str = "sith_sorcerer";
        let missions = swtor_world::quests::Missions::default();
        for sides in [
            [LightSide, Neither, DarkSide],
            [DarkSide, Neither, LightSide],
            [Neither, DarkSide, DarkSide],
            [LightSide, LightSide, Neither],
            [Neither, Neither, Neither],
        ] {
            let walk = wheel(sides);
            assert_eq!(side_of(&walk, CLASS, false, None), Neither, "none is lit");
            for i in 0..3 {
                let color = color_of(side_of(&walk, CLASS, false, Some(i)));
                // Now the player takes this reply.
                let mut walk = walk.clone();
                assert!(walk.pick_for(CLASS, false, i));
                let mut log = sim::quests::Log::default();
                let reply = walk.node().expect("the reply");
                swtor_world::story::apply_node(&missions, &mut log, reply);
                let (light, dark) = log.alignment();
                let case = format!("reply {i} of {sides:?} gives {light} and {dark}");
                assert_eq!(color == color_of(LightSide), light > 0, "{case}");
                assert_eq!(color == color_of(DarkSide), dark > 0, "{case}");
                assert_eq!(color == color_of(Neither), light + dark == 0, "{case}");
            }
        }
    }

    #[test]
    fn the_dot_is_gold_blue_or_red() {
        let gold = color_of(ForceReward::None);
        let blue = color_of(ForceReward::LightSide);
        let red = color_of(ForceReward::DarkSide);
        assert!(gold.red > 0.8 && gold.green > 0.5 && gold.blue < 0.2);
        assert!(blue.blue > 0.8 && blue.red < 0.1);
        assert!(red.red > 0.7 && red.green < 0.1 && red.blue < 0.1);
        // It changes over a few frames, and then stays as it is.
        let one = tinted(gold, blue, 0.016);
        assert!(one != gold && one != blue);
        let later = (0..40).fold(gold, |now, _| tinted(now, blue, 0.016));
        assert_eq!(later, blue);
    }

    #[test]
    fn the_lit_piece_of_the_wheel_has_the_dots_colour() {
        use flash_hud::dialog::ForceRewardType;
        for (side, of_the_hud) in [
            (ForceReward::None, ForceRewardType::None),
            (ForceReward::LightSide, ForceRewardType::LightSide),
            (ForceReward::DarkSide, ForceRewardType::DarkSide),
        ] {
            let [red, green, blue] = of_the_hud.color();
            assert_eq!(color_of(side), Color::srgb(red, green, blue).to_linear());
        }
    }

    #[test]
    fn the_dot_makes_room_for_a_sign_in_the_middle() {
        let after = |now: f32, sign: ForceReward, dot: f32, frames: usize| {
            (0..frames).fold(now, |now, _| {
                faded(now, sign, Vec2::new(0.0, -dot), 1.0 / 60.0)
            })
        };
        let light = ForceReward::LightSide;
        assert_eq!(after(0.0, light, 0.0, 60), 1.0, "it is only a glow");
        assert_eq!(after(1.0, light, 1.0, 60), 0.0, "on its reply it is whole");
        assert_eq!(after(1.0, ForceReward::None, 0.0, 60), 0.0, "no sign");
        // It fades within a few frames and not at once.
        let soon = after(0.0, light, 0.0, 3);
        assert!((0.3..0.7).contains(&soon), "{soon}");
        // Half way out it is half there.
        let half = after(0.0, light, 0.475, 60);
        assert!((half - 0.5).abs() < 0.01, "{half}");
    }

    #[test]
    fn the_huds_mouse_goes_back_to_the_lit_reply() {
        let (on, real) = (Some(Vec2::new(800.0, 700.0)), Some((40.0, 30.0)));
        let put = Put { on, real };
        assert!(put.holds(on, real));
        assert!(put.holds(Some(Vec2::new(800.4, 700.0)), real), "it settles");
        assert!(!put.holds(Some(Vec2::new(816.0, 739.0)), real), "another");
        assert!(!put.holds(None, real), "none is lit any more");
        // The player bumped the mouse, or the mouse is hidden now.
        assert!(!put.holds(on, Some((41.0, 30.0))));
        assert!(!put.holds(on, None));
        let away = Put { on: None, real };
        assert!(away.holds(None, real) && !away.holds(on, real));
    }

    #[test]
    fn replies_that_lie_the_same_way_are_no_wheel() {
        // A list right above the middle found for it.
        let list = [at(640.0, 500.0), at(640.0, 540.0), at(640.0, 580.0)];
        assert!(!told_apart(MIDDLE, &list));
        assert!(!told_apart(MIDDLE, &[at(640.0, 650.0)]));
        let hud = flash_hud::ReplyPlaces {
            wheel: Some(([640.0, 650.0], 90.0)),
            replies: vec![[540.0, 488.0, 740.0, 512.0], [540.0, 528.0, 740.0, 552.0]],
            sign: None,
        };
        assert_eq!(Places::new(&hud, Vec2::ONE).wheel, None);
    }

    #[test]
    fn the_huds_pixels_become_the_screens() {
        let hud = flash_hud::ReplyPlaces {
            wheel: Some(([960.0, 900.0], 100.0)),
            replies: vec![
                [1100.0, 800.0, 1300.0, 840.0],
                [1100.0, 960.0, 1300.0, 1000.0],
            ],
            sign: None,
        };
        let places = Places::new(&hud, Vec2::splat(0.5));
        let (middle, radius) = places.wheel.expect("a wheel");
        assert_eq!(middle, Vec2::new(480.0, 450.0));
        assert!((radius - 36.0).abs() < 1e-3, "{radius}");
        assert_eq!(places.replies[0].min, Vec2::new(550.0, 400.0));
    }

    #[test]
    fn the_dot_slides_along_a_list_and_settles_on_a_reply() {
        let down = Vec2::new(0.1, -1.0);
        let mut at = 1.5;
        let mut frames = 0;
        while at < 3.0 {
            at = slide(at, down, 4, 0.016);
            frames += 1;
            assert!(frames < 60, "{at}");
        }
        assert!(frames > 10, "it takes a moment");
        assert_eq!(slide(3.0, down, 4, 0.5), 3.0, "the list ends");
        assert_eq!(slide(0.0, -down, 4, 0.5), 0.0);
        // A light push is slower, and one to the side is none.
        let light = slide(1.0, down * 0.5, 4, 0.1);
        assert!(light > 1.0 && light < slide(1.0, down, 4, 0.1));
        assert_eq!(slide(1.0, Vec2::X, 4, 0.1), 1.0);
        let let_go = (0..60).fold(1.4, |at, _| slide(at, Vec2::ZERO, 4, 0.016));
        assert!((let_go - 1.0).abs() < 0.01, "{let_go}");
        assert_eq!(slide(0.0, down, 0, 0.1), 0.0);
    }

    #[test]
    fn the_dot_stands_left_of_the_list_between_two_replies() {
        let places = Places {
            wheel: None,
            replies: vec![at(640.0, 500.0), at(640.0, 540.0), at(640.0, 580.0)],
            sign: ForceReward::None,
        };
        let place = beside_the_list(&places, 1.5, 1.0).expect("a place");
        assert_eq!(place.y, 560.0);
        assert!(place.x < 540.0);
        assert_eq!(
            beside_the_list(&places, 2.0, 1.0).expect("a place").y,
            580.0
        );
        assert_eq!(beside_the_list(&places, 7.0, 1.0), None);
    }

    /// Draws the dot at rest, on each of three replies, and faded to a glow after
    /// the stick was let go. It is there to look at the pictures and does not pass
    /// or fail. The picture in `DOT_BACK` stands for the game, such as a screenshot
    /// of 1280 by 800.
    ///
    /// `DOT_OUT=<folder> cargo test -p openhero dot_pictures -- --ignored`
    #[test]
    #[ignore = "draws pictures; needs a graphics driver"]
    fn dot_pictures() {
        use bevy::render::render_resource::{TextureFormat, TextureUsages};
        use bevy::render::view::screenshot::{Screenshot, save_to_disk};
        use bevy::time::TimeUpdateStrategy;
        use std::time::Duration;

        const SIZE: Vec2 = Vec2::new(1280.0, 800.0);
        let out = std::env::var("DOT_OUT").expect("DOT_OUT");
        let mut app = App::new();
        #[cfg(target_os = "linux")]
        crate::insert_dlss_project_id(&mut app);
        app.add_plugins(
            DefaultPlugins
                .set(bevy::window::WindowPlugin {
                    primary_window: None,
                    exit_condition: bevy::window::ExitCondition::DontExit,
                    ..default()
                })
                .disable::<bevy::winit::WinitPlugin>()
                .disable::<bevy::log::LogPlugin>(),
        )
        .add_plugins(reply_ball::ReplyBallPlugin)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            20,
        )));
        let (width, height) = (SIZE.x as u32, SIZE.y as u32);
        let mut image =
            Image::new_target_texture(width, height, TextureFormat::Rgba8UnormSrgb, None);
        image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let image = app.world_mut().resource_mut::<Assets<Image>>().add(image);
        app.world_mut().spawn((
            Camera2d,
            bevy::camera::RenderTarget::Image(image.clone().into()),
            IsDefaultUiCamera,
        ));
        if let Ok(path) = std::env::var("DOT_BACK") {
            let bytes = std::fs::read(&path).expect("the picture");
            let back = Image::from_buffer(
                &bytes,
                bevy::image::ImageType::Extension(path.rsplit('.').next().unwrap_or("png")),
                bevy::image::CompressedImageFormats::NONE,
                true,
                bevy::image::ImageSampler::Default,
                bevy::asset::RenderAssetUsages::default(),
            )
            .expect("a picture");
            let back = app.world_mut().resource_mut::<Assets<Image>>().add(back);
            app.world_mut().spawn((
                ImageNode::new(back),
                Node {
                    width: Val::Px(SIZE.x),
                    height: Val::Px(SIZE.y),
                    ..default()
                },
            ));
        }
        let places = Places::new(&tython(), Vec2::ONE);
        let (middle, room) = places.wheel.expect("a wheel");
        let unit = SIZE.y / 720.0;
        let ball = app
            .world_mut()
            .resource_mut::<Assets<ReplyBall>>()
            .add(ReplyBall::new(color_of(ForceReward::None), 0.0));
        let shown = ball.clone();
        app.add_systems(Startup, move |mut commands: Commands| {
            spawn(&mut commands, None, shown.clone());
        });
        app.finish();
        app.cleanup();
        let at_rest = Vec2::new(0.09, -0.11);
        for (name, stick, side, faded) in [
            ("at rest", at_rest, ForceReward::None, 0.0),
            (
                "dark side",
                Vec2::new(0.75, 0.65),
                ForceReward::DarkSide,
                0.0,
            ),
            ("dark side faded", at_rest, ForceReward::DarkSide, 1.0),
            ("light side", Vec2::X, ForceReward::LightSide, 0.0),
            ("light side faded", at_rest, ForceReward::LightSide, 1.0),
            ("neutral", Vec2::new(0.65, -0.75), ForceReward::None, 0.0),
        ] {
            let lit = pointed_at(without_drift(stick, 0.15), middle, &places.replies, None);
            let place = lit.map(|i| places.replies[i]);
            let way = place.map(|place| way_to(middle, &place));
            let dot = with_glow(middle + goes_to(stick, 0.15, way) * room, unit);
            for frame_number in 0..30 {
                app.update();
                std::thread::sleep(Duration::from_millis(15));
                if frame_number > 0 {
                    continue;
                }
                let world = app.world_mut();
                *world
                    .resource_mut::<Assets<ReplyBall>>()
                    .get_mut(&ball)
                    .expect("the ball") = ReplyBall::new(color_of(side), faded);
                let mut parts = world.query::<(&Part, &mut Node, &mut Visibility)>();
                for (part, mut node, mut shown) in parts.iter_mut(world) {
                    let at = (*part == Part::Dot).then_some(dot);
                    *shown = if at.is_some() {
                        Visibility::Visible
                    } else {
                        Visibility::Hidden
                    };
                    let at = at.unwrap_or_default();
                    (node.left, node.top) = (Val::Px(at.min.x), Val::Px(at.min.y));
                    (node.width, node.height) = (Val::Px(at.width()), Val::Px(at.height()));
                }
            }
            app.world_mut()
                .spawn(Screenshot::image(image.clone()))
                .observe(save_to_disk(format!("{out}/{name}.png")));
            for _ in 0..12 {
                app.update();
                std::thread::sleep(Duration::from_millis(15));
            }
        }
    }
}
