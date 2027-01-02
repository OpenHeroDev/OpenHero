//! The buttons of the gamepad in use, as small drawings and as words.
//!
//! OpenHero draws them itself from circles, bars and letters, because SWTOR
//! has no pictures of them. Their bodies have the colours of SWTOR's interface,
//! and the letters and shapes those of the gamepads. The hint bar
//! uses [`draw`], and a tooltip that names a button uses [`press_to`]. A text
//! about the game's controls uses [`source_name`]. The Xbox names are those of
//! [`input::options::source_name`].

use std::borrow::Cow;
use std::sync::OnceLock;
#[cfg(not(test))]
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

use bevy::input::gamepad::Gamepad;
use bevy::prelude::*;
use input::{PadButton, Source};

pub(crate) use super::device::Role;
use super::nav::Dir;
use super::steam_pads::{self, RealPad, SteamPads, VALVE};
use super::targets::{Actions, Axis};
use super::{MenuFocus, MenuFocusSet, MenuFocusSettings, Symbols};
use crate::flash::retail_ui::TEXT_BRIGHT;
use crate::flash::ui_theme;

/// The inside of a drawn button, and its rim.
const BODY: Color = Color::srgb(0.0, 0.07, 0.13);
const RIM: Color = TEXT_BRIGHT;
/// The cap of a stick.
const CAP: Color = Color::srgb(0.04, 0.18, 0.28);
const PLAIN: Color = TEXT_BRIGHT;
const GREEN: Color = Color::srgb(0.49, 0.83, 0.42);
const RED: Color = Color::srgb(0.96, 0.45, 0.42);
const BLUE: Color = Color::srgb(0.47, 0.70, 0.98);
const YELLOW: Color = Color::srgb(0.97, 0.80, 0.33);
const PINK: Color = Color::srgb(0.93, 0.60, 0.80);

/// Whose buttons are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) enum Family {
    #[default]
    Xbox,
    PlayStation,
    Nintendo,
    SteamDeck,
    /// A Nintendo gamepad behind Steam. Steam goes by the letters there and
    /// not by the places, so the button on the right is the game's A button.
    NintendoBySteam,
}

#[cfg(test)]
impl Family {
    pub(crate) const ALL: [Self; 5] = [
        Self::Xbox,
        Self::PlayStation,
        Self::Nintendo,
        Self::SteamDeck,
        Self::NintendoBySteam,
    ];
}

/// One thing on the gamepad that a hint can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Symbol {
    Button(PadButton),
    /// The whole D-pad, or the half of it that runs along the axis.
    DPad(Option<Axis>),
    LeftStick,
    RightStick,
}

/// The buttons to show now.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct PadSymbols {
    pub family: Family,
    /// The player swapped A and B.
    pub swap: bool,
    /// What the gamepad used last looks like.
    detected: Family,
    /// It is one that Steam passes on.
    by_steam: bool,
}

impl PadSymbols {
    /// The drawing of the button that has this use in menus.
    pub(crate) fn of(self, role: Role) -> Symbol {
        Symbol::Button(button_of(role, self.swap))
    }
}

pub(crate) struct SymbolsPlugin;

impl Plugin for SymbolsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PadSymbols>()
            .insert_resource(SteamPads::from_steam())
            .add_systems(PreUpdate, choose.after(MenuFocusSet::Read));
    }
}

/// The button that has this use in menus. It is the other way round from
/// [`Role::of`].
pub(crate) fn button_of(role: Role, swap_a_and_b: bool) -> PadButton {
    use PadButton as P;
    match role {
        Role::Move(Dir::Up) => P::DPadUp,
        Role::Move(Dir::Down) => P::DPadDown,
        Role::Move(Dir::Left) => P::DPadLeft,
        Role::Move(Dir::Right) => P::DPadRight,
        Role::Accept if swap_a_and_b => P::East,
        Role::Back if swap_a_and_b => P::South,
        Role::Accept => P::South,
        Role::Back => P::East,
        Role::Second => P::West,
        Role::Options => P::North,
        Role::Tab(by) if by < 0 => P::LeftBumper,
        Role::Tab(_) => P::RightBumper,
        Role::Page(by) if by < 0 => P::LeftTrigger,
        Role::Page(_) => P::RightTrigger,
        Role::Start => P::Start,
        Role::FreePointer => P::RightStick,
    }
}

/// Whose buttons a gamepad has, by its maker's USB number and its name. While
/// Steam does not say what is behind its own gamepad, that one counts as the
/// Deck's on a Steam Deck. A maker that copies the Xbox layout gets it.
fn family_of(vendor: Option<u16>, name: &str, on_deck: bool) -> Family {
    const SONY: u16 = 0x054c;
    const NINTENDO: u16 = 0x057e;
    let name = name.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    if vendor == Some(SONY) || has(&["dualsense", "dualshock", "playstation", "ps4", "ps5"]) {
        Family::PlayStation
    } else if vendor == Some(NINTENDO) || has(&["nintendo", "joy-con", "switch pro"]) {
        Family::Nintendo
    } else if has(&["steam deck"]) || (on_deck && (vendor == Some(VALVE) || has(&["steam"]))) {
        Family::SteamDeck
    } else {
        Family::Xbox
    }
}

/// Whose buttons a gamepad has that Steam passes on. Valve's own gamepads have
/// those of the Steam Deck.
fn family_by_steam(pad: &RealPad) -> Family {
    let family = match pad.kind.as_str() {
        "ps3" | "ps4" | "ps5" => Family::PlayStation,
        "xbox360" | "xboxone" => Family::Xbox,
        "switchpro" | "joyconleft" | "joyconright" | "joyconpair" => Family::Nintendo,
        _ => family_of(pad.vendor, &pad.name, true),
    };
    match family {
        Family::Nintendo => Family::NintendoBySteam,
        other => other,
    }
}

/// Steam sets this variable for the programs it starts on a Steam Deck.
fn on_steam_deck() -> bool {
    static ANSWER: OnceLock<bool> = OnceLock::new();
    *ANSWER.get_or_init(|| std::env::var("SteamDeck").is_ok_and(|v| v == "1"))
}

fn shown(setting: Symbols, detected: Family, by_steam: bool) -> Family {
    match setting {
        Symbols::Automatic => detected,
        Symbols::Xbox => Family::Xbox,
        Symbols::PlayStation => Family::PlayStation,
        Symbols::Nintendo if by_steam => Family::NintendoBySteam,
        Symbols::Nintendo => Family::Nintendo,
        Symbols::SteamDeck => Family::SteamDeck,
    }
}

/// Follows the gamepad that was used last.
fn choose(
    pads: Query<(Entity, Ref<Gamepad>, Option<&Name>)>,
    mut gone: RemovedComponents<Gamepad>,
    settings: Res<MenuFocusSettings>,
    focus: Res<MenuFocus>,
    mut steam: ResMut<SteamPads>,
    mut symbols: ResMut<PadSymbols>,
    mut last: Local<Option<Entity>>,
    mut told: Local<String>,
) {
    let came_or_went = gone.read().count() > 0 || pads.iter().any(|(_, pad, _)| pad.is_added());
    let others = steam.look(Instant::now(), came_or_went);
    // A gamepad that Steam passes on may report by itself too. Steam knows
    // better what it is.
    let own = || pads.iter().filter(|(_, pad, _)| !steam.passes_on(pad));
    let used = own().find(|(_, pad, _)| {
        pad.digital().get_just_pressed().next().is_some()
            // The only gamepad needs no press.
            || (pad.is_added() && own().count() == 1)
    });
    if let Some((id, pad, _)) = &used {
        *last = Some(*id);
        if steam_pads::is_steams_own(pad) {
            steam.note_use();
        }
    }

    let mut now = *symbols;
    if (used.is_some() || others)
        && let Some((_, pad, name)) = last.and_then(|id| pads.get(id).ok())
    {
        let name = name.map_or("", Name::as_str);
        now.by_steam = steam_pads::is_steams_own(&pad);
        let real = steam.in_use().filter(|_| now.by_steam);
        let about = match real {
            Some(real) => {
                now.detected = family_by_steam(real);
                format!("{real}, which Steam passes on")
            }
            None => {
                now.detected = family_of(pad.vendor_id(), name, on_steam_deck());
                format!("\"{name}\"")
            }
        };
        if *told != about {
            let family = now.detected;
            info!("The gamepad in use is {about}. Its symbols are those for {family:?}.");
            *told = about;
        }
    }
    now.family = shown(settings.symbols, now.detected, now.by_steam);
    now.swap = settings.swap_a_and_b;
    symbols.set_if_neq(now);
    set_words(pack(focus.is_shown(), now));
}

// --- Words ----------------------------------------------------------------

/// What texts name, because much of the code that writes them has no access to
/// Bevy's resources: whether a gamepad is in use, A and B swapped, and the
/// family. It is 0, the mouse, until [`choose`] runs.
#[cfg(not(test))]
static WORDS: AtomicU8 = AtomicU8::new(0);

// Tests run side by side, so each has words of its own.
#[cfg(test)]
thread_local! {
    static WORDS: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

fn set_words(words: u8) {
    #[cfg(not(test))]
    WORDS.store(words, Ordering::Relaxed);
    #[cfg(test)]
    WORDS.set(words);
}

fn pack(pad: bool, symbols: PadSymbols) -> u8 {
    u8::from(pad) | u8::from(symbols.swap) << 1 | (symbols.family as u8) << 2
}

fn unpack(words: u8) -> (bool, PadSymbols) {
    let family = match words >> 2 {
        1 => Family::PlayStation,
        2 => Family::Nintendo,
        3 => Family::SteamDeck,
        4 => Family::NintendoBySteam,
        _ => Family::Xbox,
    };
    let symbols = PadSymbols {
        family,
        swap: words & 2 != 0,
        detected: family,
        by_steam: false,
    };
    (words & 1 != 0, symbols)
}

fn words() -> (bool, PadSymbols) {
    #[cfg(not(test))]
    let words = WORDS.load(Ordering::Relaxed);
    #[cfg(test)]
    let words = WORDS.get();
    unpack(words)
}

/// Whether a tooltip should name the gamepad's buttons and not the mouse's.
pub(crate) fn pad_in_use() -> bool {
    words().0
}

/// A sentence for a tooltip, such as "Press X to equip."
pub(crate) fn press_to(role: Role, what: &str) -> String {
    sentence(words().1, role, what)
}

fn sentence(symbols: PadSymbols, role: Role, what: &str) -> String {
    let button = name(symbols.family, button_of(role, symbols.swap));
    format!("Press {button} to {}.", what.to_lowercase())
}

/// A sentence for the tooltip of something that can be dragged.
pub(crate) fn hold_to_pick_up() -> String {
    let button = role_name(Role::Accept);
    format!("Hold {button} and press the D-pad to pick it up.")
}

/// What a tooltip says about the gamepad for a target with these actions, one
/// sentence for each line.
pub(crate) fn tip_lines(actions: &Actions) -> Vec<String> {
    let mut out = Vec::new();
    if actions.lifts() {
        out.push(press_to(Role::Accept, "pick it up"));
    } else if let Some(click) = &actions.click {
        out.push(press_to(Role::Accept, click));
    }
    if let Some(second) = &actions.second
        && actions.click != actions.second
    {
        out.push(press_to(Role::Second, second));
    }
    if actions.options.is_some() {
        out.push(press_to(Role::Options, "see the options"));
    }
    if actions.drag && !actions.lifts() {
        out.push(hold_to_pick_up());
    }
    out
}

/// What the button with this use in menus is called on the gamepad in use.
pub(crate) fn role_name(role: Role) -> Cow<'static, str> {
    let symbols = words().1;
    name(symbols.family, button_of(role, symbols.swap))
}

/// What a button is called.
pub(crate) fn name(family: Family, button: PadButton) -> Cow<'static, str> {
    use PadButton as P;
    let own = match (family, button) {
        (Family::PlayStation, P::South) => "Cross",
        (Family::PlayStation, P::East) => "Circle",
        (Family::PlayStation, P::West) => "Square",
        (Family::PlayStation, P::North) => "Triangle",
        (Family::PlayStation, P::Select) => "Create",
        (Family::PlayStation, P::Start) => "Options",
        (Family::PlayStation | Family::SteamDeck, P::LeftBumper) => "L1",
        (Family::PlayStation | Family::SteamDeck, P::RightBumper) => "R1",
        (Family::PlayStation | Family::SteamDeck, P::LeftTrigger) => "L2",
        (Family::PlayStation | Family::SteamDeck, P::RightTrigger) => "R2",
        (Family::PlayStation | Family::SteamDeck, P::LeftStick) => "L3",
        (Family::PlayStation | Family::SteamDeck, P::RightStick) => "R3",
        // The same letters as on an Xbox gamepad, in other places.
        (Family::Nintendo, P::South) => "B",
        (Family::Nintendo, P::East) => "A",
        (Family::Nintendo, P::West) => "Y",
        (Family::Nintendo, P::North) => "X",
        (Family::Nintendo | Family::NintendoBySteam, P::LeftBumper) => "L",
        (Family::Nintendo | Family::NintendoBySteam, P::RightBumper) => "R",
        (Family::Nintendo | Family::NintendoBySteam, P::LeftTrigger) => "ZL",
        (Family::Nintendo | Family::NintendoBySteam, P::RightTrigger) => "ZR",
        (Family::Nintendo | Family::NintendoBySteam, P::Select) => "-",
        (Family::Nintendo | Family::NintendoBySteam, P::Start) => "+",
        (_, P::LeftStick) => "LS",
        (_, P::RightStick) => "RS",
        _ => return input::options::source_name(&Source::Pad(button)).into(),
    };
    own.into()
}

/// Whose buttons a text should name, for a window that has to know when to draw
/// itself again.
pub(crate) fn family_in_words() -> Family {
    words().1.family
}

/// A key or button of the game's controls. A button has the name that is on
/// the gamepad in use.
pub(crate) fn source_name(source: &Source) -> String {
    let own = |button: &PadButton| name(family_in_words(), *button);
    match source {
        Source::Pad(button) => own(button).into(),
        Source::PadHold(button) => format!("{} held", own(button)),
        other => input::options::source_name(other),
    }
}

// --- Drawings -------------------------------------------------------------

/// What a button looks like.
#[derive(Debug, Clone, PartialEq)]
enum Look {
    /// A round button with a letter.
    Letter(Cow<'static, str>, Color),
    Cross,
    Circle,
    Square,
    Triangle,
    /// The three lines on the Menu button.
    Menu,
    /// Any other button: its name on a wide one.
    Wide(Cow<'static, str>),
}

/// Whether the drawing of a button is wider than it is high.
pub(crate) fn is_wide(button: PadButton) -> bool {
    use PadButton as P;
    !matches!(button, P::South | P::East | P::West | P::North)
}

fn look(family: Family, button: PadButton) -> Look {
    use PadButton as P;
    let letter = |tone| Look::Letter(name(family, button), tone);
    match (family, button) {
        (Family::PlayStation, P::South) => Look::Cross,
        (Family::PlayStation, P::East) => Look::Circle,
        (Family::PlayStation, P::West) => Look::Square,
        (Family::PlayStation, P::North) => Look::Triangle,
        (Family::Xbox, P::South) => letter(GREEN),
        (Family::Xbox, P::East) => letter(RED),
        (Family::Xbox, P::West) => letter(BLUE),
        (Family::Xbox, P::North) => letter(YELLOW),
        (_, P::South | P::East | P::West | P::North) => letter(PLAIN),
        (Family::Xbox | Family::SteamDeck, P::Start) => Look::Menu,
        _ => Look::Wide(name(family, button)),
    }
}

/// A straight line of a drawing. Its middle and its length are parts of the
/// drawing's size, and it is turned clockwise by some degrees.
type Line = (f32, f32, f32, f32);

const CROSS: [Line; 2] = [(0.5, 0.5, 0.52, 45.0), (0.5, 0.5, 0.52, -45.0)];
/// Three sides of the same length around the middle.
const TRIANGLE: [Line; 3] = [
    (0.5, 0.635, 0.47, 0.0),
    (0.383, 0.432, 0.47, -60.0),
    (0.617, 0.432, 0.47, 60.0),
];

/// Draws a symbol that is `size` high, in the pixels of [`Val::Px`].
pub(crate) fn draw(
    to: &mut ChildSpawnerCommands,
    family: Family,
    symbol: Symbol,
    size: f32,
    font: Option<&Handle<Font>>,
) {
    let line = (size * 0.075).max(1.0);
    let text = |text: Cow<'static, str>, part: f32, tone: Color| {
        (
            Text::new(text),
            ui_theme::text_font(font, size * part),
            TextColor(tone),
            TextLayout::no_wrap(),
        )
    };
    match symbol {
        Symbol::Button(button) => match look(family, button) {
            Look::Letter(letter, tone) => {
                to.spawn(disc(size, line, RIM))
                    .with_children(|b| _ = b.spawn(text(letter, 0.62, tone)));
            }
            Look::Cross => {
                to.spawn(disc(size, line, RIM))
                    .with_children(|b| lines(b, &CROSS, size, line, BLUE));
            }
            Look::Triangle => {
                to.spawn(disc(size, line, RIM))
                    .with_children(|b| lines(b, &TRIANGLE, size, line, GREEN));
            }
            Look::Circle => {
                to.spawn(disc(size, line, RIM))
                    .with_children(|b| _ = b.spawn(outline(size * 0.5, line, true, RED)));
            }
            Look::Square => {
                to.spawn(disc(size, line, RIM))
                    .with_children(|b| _ = b.spawn(outline(size * 0.44, line, false, PINK)));
            }
            Look::Menu => {
                to.spawn(wide(size, line))
                    .with_children(|b| menu_lines(b, size));
            }
            Look::Wide(name) => {
                to.spawn(wide(size, line))
                    .with_children(|b| _ = b.spawn(text(name, 0.52, PLAIN)));
            }
        },
        Symbol::LeftStick | Symbol::RightStick => {
            let left = symbol == Symbol::LeftStick;
            let side = if left { "L" } else { "R" };
            // A stick from above: its cap inside the ring it moves in.
            to.spawn(disc(size, line, RIM.with_alpha(0.55)))
                .with_children(|b| {
                    b.spawn((outline(size * 0.68, line, true, RIM), BackgroundColor(CAP)))
                        .with_children(|b| _ = b.spawn(text(side.into(), 0.44, PLAIN)));
                });
        }
        Symbol::DPad(axis) => {
            to.spawn(Node {
                width: Val::Px(size),
                height: Val::Px(size),
                flex_shrink: 0.0,
                ..default()
            })
            .with_children(|b| {
                let (long, thick) = (size * 0.86, size * 0.3);
                // The bar that counts comes last, over the other one.
                let mut bars = [(Axis::Across, long, thick), (Axis::Down, thick, long)];
                if axis == Some(Axis::Across) {
                    bars.reverse();
                }
                for (along, w, h) in bars {
                    let on = axis.is_none_or(|a| a == along);
                    b.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px((size - w) * 0.5),
                            top: Val::Px((size - h) * 0.5),
                            width: Val::Px(w),
                            height: Val::Px(h),
                            border_radius: ui_theme::radius(size * 0.06),
                            ..default()
                        },
                        BackgroundColor(if on { RIM } else { RIM.with_alpha(0.3) }),
                    ));
                }
            });
        }
    }
}

/// The round body of a button.
fn disc(size: f32, line: f32, rim: Color) -> impl Bundle {
    (outline(size, line, true, rim), BackgroundColor(BODY))
}

/// The body of a button that is not round.
fn wide(size: f32, line: f32) -> impl Bundle {
    let node = Node {
        min_width: Val::Px(size * 1.3),
        height: Val::Px(size * 0.86),
        padding: UiRect::horizontal(Val::Px(size * 0.24)),
        border: UiRect::all(Val::Px(line)),
        border_radius: ui_theme::radius(size * 0.26),
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        flex_shrink: 0.0,
        ..default()
    };
    (node, BackgroundColor(BODY), BorderColor::all(RIM))
}

/// The three lines on the Menu button. They are whole pixels high and apart, so
/// that all three look alike on a small screen too.
fn menu_lines(to: &mut ChildSpawnerCommands, size: f32) {
    let whole = |part: f32| (size * part).round().max(1.0);
    to.spawn(Node {
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(whole(0.12)),
        ..default()
    })
    .with_children(|b| {
        for _ in 0..3 {
            b.spawn((
                Node {
                    width: Val::Px(whole(0.56)),
                    height: Val::Px(whole(0.09)),
                    ..default()
                },
                BackgroundColor(PLAIN),
            ));
        }
    });
}

fn outline(size: f32, line: f32, round: bool, tone: Color) -> (Node, BorderColor) {
    let node = Node {
        width: Val::Px(size),
        height: Val::Px(size),
        border: UiRect::all(Val::Px(line)),
        border_radius: if round {
            BorderRadius::MAX
        } else {
            BorderRadius::ZERO
        },
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        flex_shrink: 0.0,
        ..default()
    };
    (node, BorderColor::all(tone))
}

fn lines(to: &mut ChildSpawnerCommands, all: &[Line], size: f32, thick: f32, tone: Color) {
    let thick = thick * 1.3;
    for &(x, y, long, turn) in all {
        let long = long * size + thick * 0.5;
        // An absolute place counts from inside the button's rim.
        let rim = (size * 0.075).max(1.0);
        to.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(x * size - rim - long * 0.5),
                top: Val::Px(y * size - rim - thick * 0.5),
                width: Val::Px(long),
                height: Val::Px(thick),
                border_radius: BorderRadius::MAX,
                ..default()
            },
            UiTransform::from_rotation(Rot2::degrees(turn)),
            BackgroundColor(tone),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::input::InputSystems;

    #[test]
    fn the_symbols_follow_the_gamepad() {
        let of = |vendor, name| family_of(vendor, name, false);
        assert_eq!(of(Some(0x045e), "Xbox Wireless Controller"), Family::Xbox);
        assert_eq!(of(Some(0x054c), "Wireless Controller"), Family::PlayStation);
        assert_eq!(
            of(None, "Sony DualSense Wireless Controller"),
            Family::PlayStation
        );
        assert_eq!(of(Some(0x057e), "Pro Controller"), Family::Nintendo);
        assert_eq!(of(None, "Nintendo Switch Pro Controller"), Family::Nintendo);
        assert_eq!(of(None, ""), Family::Xbox);
        assert_eq!(of(Some(0x2dc8), "8BitDo Ultimate"), Family::Xbox);
    }

    #[test]
    fn steams_own_gamepad_is_the_decks_only_on_a_deck() {
        let name = "Microsoft X-Box 360 pad 0";
        assert_eq!(family_of(Some(0x28de), name, true), Family::SteamDeck);
        assert_eq!(family_of(Some(0x28de), name, false), Family::Xbox);
        assert_eq!(
            family_of(None, "Valve Steam Deck Controller", false),
            Family::SteamDeck
        );
        // A gamepad that Steam leaves alone keeps its own symbols there.
        assert_eq!(
            family_of(Some(0x054c), "Wireless Controller", true),
            Family::PlayStation
        );
    }

    #[test]
    fn steam_knows_what_is_behind_its_own_gamepad() {
        let of = |name: &str, vendor, kind: &str| {
            family_by_steam(&RealPad {
                name: name.into(),
                vendor: Some(vendor),
                kind: kind.into(),
                ..default()
            })
        };
        let deck = of("Steam Deck Controller", VALVE, "unknown");
        assert_eq!(deck, Family::SteamDeck);
        assert_eq!(of("Steam Controller", VALVE, "unknown"), Family::SteamDeck);
        assert_eq!(of("PS4 Controller", 0x054c, "ps4"), Family::PlayStation);
        // A copy from another maker.
        assert_eq!(of("Fighting Stick", 0x0f0d, "ps5"), Family::PlayStation);
        assert_eq!(of("Xbox One Controller", 0x045e, "xboxone"), Family::Xbox);
        assert_eq!(of("8BitDo Ultimate", 0x2dc8, "standard"), Family::Xbox);
        // Without a word that this code knows, the maker decides.
        let odd = of("DualSense", 0x054c, "ps6");
        assert_eq!(odd, Family::PlayStation);

        // The A button accepts there, and it is on the right.
        let nintendo = of("Pro Controller", 0x057e, "switchpro");
        assert_eq!(nintendo, Family::NintendoBySteam);
        assert_eq!(name(nintendo, button_of(Role::Accept, false)), "A");
        assert_eq!(name(nintendo, button_of(Role::Second, false)), "X");
        assert_eq!(name(nintendo, PadButton::LeftTrigger), "ZL");
        // One that the game reads itself goes by the places.
        assert_eq!(name(Family::Nintendo, button_of(Role::Accept, false)), "B");
    }

    #[test]
    fn the_setting_goes_before_the_gamepad() {
        let shown = |setting| shown(setting, Family::PlayStation, false);
        assert_eq!(shown(Symbols::Automatic), Family::PlayStation);
        assert_eq!(shown(Symbols::Xbox), Family::Xbox);
        assert_eq!(shown(Symbols::Nintendo), Family::Nintendo);
        assert_eq!(shown(Symbols::SteamDeck), Family::SteamDeck);
        let by_steam = super::shown(Symbols::Nintendo, Family::SteamDeck, true);
        assert_eq!(by_steam, Family::NintendoBySteam);
    }

    /// The symbols with real gamepads and Steam's file.
    struct Test {
        app: App,
        file: std::path::PathBuf,
    }

    impl Test {
        fn new(name: &str) -> Self {
            let file = format!("openhero-{name}-{}.txt", std::process::id());
            let file = std::env::temp_dir().join(file);
            let _ = std::fs::remove_file(&file);
            let mut app = App::new();
            app.add_plugins(bevy::input::InputPlugin)
                .configure_sets(PreUpdate, MenuFocusSet::Read.after(InputSystems))
                .init_resource::<MenuFocusSettings>()
                .init_resource::<MenuFocus>()
                .add_plugins(SymbolsPlugin)
                .insert_resource(SteamPads::from_file(Some(file.clone())));
            Self { app, file }
        }

        /// Steam writes about its gamepads: the maker's number and the word
        /// for each.
        fn steam_has(&self, pads: &[(u16, &str)]) {
            let slot = |(n, (vendor, kind)): (usize, &(u16, &str))| {
                format!("[slot {n}]\nname=Pad\nVID={vendor:#06x}\nPID=0x0001\ntype={kind}\n")
            };
            let text: String = pads.iter().enumerate().map(slot).collect();
            std::fs::write(&self.file, text).unwrap();
        }

        fn connect(&mut self, vendor: u16, product: u16) -> Entity {
            use bevy::input::gamepad::{GamepadConnection, GamepadConnectionEvent};
            let pad = self.app.world_mut().spawn_empty().id();
            let connection = GamepadConnection::Connected {
                name: "Pad".into(),
                vendor_id: Some(vendor),
                product_id: Some(product),
            };
            let event = GamepadConnectionEvent::new(pad, connection);
            self.app.world_mut().write_message(event);
            self.app.update();
            pad
        }

        fn press(&mut self, pad: Entity) -> Family {
            use bevy::input::gamepad::{RawGamepadButtonChangedEvent, RawGamepadEvent};
            for value in [1.0, 0.0] {
                let event = RawGamepadButtonChangedEvent::new(pad, GamepadButton::South, value);
                let event = RawGamepadEvent::from(event);
                self.app.world_mut().write_message(event);
                self.app.update();
            }
            self.family()
        }

        fn family(&self) -> Family {
            self.app.world().resource::<PadSymbols>().family
        }
    }

    impl Drop for Test {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.file);
        }
    }

    #[test]
    fn the_symbols_follow_the_real_gamepad_behind_steam() {
        let mut test = Test::new("behind-steam");
        test.steam_has(&[(0x054c, "ps4")]);
        let steams = test.connect(VALVE, 0x11ff);
        assert_eq!(test.family(), Family::PlayStation, "it needs no press");
        assert_eq!(test.press(steams), Family::PlayStation);

        // The same gamepad reports by itself too, under a name that says less.
        test.steam_has(&[(0x2dc8, "ps5")]);
        let real = test.connect(0x2dc8, 0x0001);
        assert_eq!(test.family(), Family::PlayStation);
        assert_eq!(test.press(real), Family::PlayStation);
        assert_eq!(test.press(steams), Family::PlayStation);

        // One that Steam leaves alone.
        let other = test.connect(0x045e, 0x0b12);
        assert_eq!(test.family(), Family::PlayStation, "nobody used it yet");
        assert_eq!(test.press(other), Family::Xbox);
        assert_eq!(test.press(steams), Family::PlayStation);
    }

    #[test]
    fn without_steams_file_the_symbols_are_a_guess() {
        let mut test = Test::new("no-file");
        let steams = test.connect(VALVE, 0x11ff);
        let guess = if on_steam_deck() {
            Family::SteamDeck
        } else {
            Family::Xbox
        };
        assert_eq!(test.press(steams), guess);
    }

    #[test]
    fn the_buttons_are_those_that_the_menus_read() {
        use GamepadButton as G;
        use PadButton as P;
        let pairs = [
            (G::South, P::South),
            (G::East, P::East),
            (G::West, P::West),
            (G::North, P::North),
            (G::LeftTrigger, P::LeftBumper),
            (G::RightTrigger, P::RightBumper),
            (G::LeftTrigger2, P::LeftTrigger),
            (G::RightTrigger2, P::RightTrigger),
            (G::Start, P::Start),
            (G::RightThumb, P::RightStick),
            (G::DPadUp, P::DPadUp),
            (G::DPadDown, P::DPadDown),
            (G::DPadLeft, P::DPadLeft),
            (G::DPadRight, P::DPadRight),
        ];
        for swap in [false, true] {
            for (real, named) in pairs {
                let role = Role::of(real, swap).unwrap();
                assert_eq!(button_of(role, swap), named, "{role:?}");
            }
        }
    }

    #[test]
    fn every_family_names_its_buttons_differently_from_each_other() {
        use PadButton as P;
        let all = [
            P::South,
            P::East,
            P::West,
            P::North,
            P::LeftBumper,
            P::RightBumper,
            P::LeftTrigger,
            P::RightTrigger,
            P::Select,
            P::Start,
            P::LeftStick,
            P::RightStick,
        ];
        for family in Family::ALL {
            let names: std::collections::HashSet<_> =
                all.iter().map(|b| name(family, *b)).collect();
            assert_eq!(names.len(), all.len(), "{family:?}");
        }
        assert_eq!(name(Family::Xbox, P::LeftBumper), "LB");
        // The button on the right is A there.
        assert_eq!(name(Family::Nintendo, P::East), "A");
        assert_eq!(look(Family::PlayStation, P::North), Look::Triangle);
        assert_eq!(
            look(Family::SteamDeck, P::LeftBumper),
            Look::Wide("L1".into())
        );
    }

    #[test]
    fn tooltips_name_the_button() {
        let symbols = |family, swap| PadSymbols {
            family,
            swap,
            ..default()
        };
        let xbox = symbols(Family::Xbox, false);
        assert_eq!(sentence(xbox, Role::Second, "Equip"), "Press X to equip.");
        let sony = symbols(Family::PlayStation, true);
        assert_eq!(sentence(sony, Role::Accept, "Use"), "Press Circle to use.");
    }

    #[test]
    fn the_words_survive_their_packing() {
        for family in Family::ALL {
            for (pad, swap) in [(false, false), (true, false), (false, true), (true, true)] {
                let symbols = PadSymbols {
                    family,
                    swap,
                    detected: family,
                    by_steam: false,
                };
                assert_eq!(unpack(pack(pad, symbols)), (pad, symbols));
            }
        }
    }

    #[test]
    fn every_symbol_is_drawn_and_takes_no_mouse() {
        let mut app = App::new();
        app.add_systems(Startup, |mut commands: Commands| {
            for family in Family::ALL {
                commands.spawn(Node::default()).with_children(|to| {
                    for role in [
                        Role::Accept,
                        Role::Back,
                        Role::Second,
                        Role::Options,
                        Role::Tab(1),
                        Role::Start,
                    ] {
                        let symbol = Symbol::Button(button_of(role, false));
                        draw(to, family, symbol, 20.0, None);
                    }
                    draw(to, family, Symbol::LeftStick, 20.0, None);
                    draw(to, family, Symbol::RightStick, 20.0, None);
                    draw(to, family, Symbol::DPad(Some(Axis::Down)), 20.0, None);
                });
            }
        });
        app.update();
        let world = app.world_mut();
        let mut roots = world.query_filtered::<&Children, Without<ChildOf>>();
        let counts: Vec<usize> = roots.iter(world).map(|c| c.len()).collect();
        assert_eq!(counts, [9; Family::ALL.len()]);
        let mut answering = world.query_filtered::<(), With<Interaction>>();
        assert_eq!(answering.iter(world).count(), 0);
    }

    #[test]
    fn a_tooltip_names_each_button_once() {
        let mut actions = Actions {
            click: Some("Use".into()),
            second: Some("Use".into()),
            options: Some("Options".into()),
            drag: true,
            ..default()
        };
        // The names of the buttons are those of the gamepad in use, which
        // another test may have changed, so only the ends are compared.
        let ends = |actions: &Actions| -> Vec<bool> {
            let ends = ["to use.", "to equip.", "to see the options.", "pick it up."];
            let lines = tip_lines(actions);
            let has = |end: &&str| lines.iter().filter(|l| l.ends_with(*end)).count() == 1;
            ends.iter().map(has).collect()
        };
        assert_eq!(ends(&actions), [true, false, true, true]);
        assert_eq!(tip_lines(&actions).len(), 3);
        actions.second = Some("Equip".into());
        assert_eq!(ends(&actions), [true; 4]);
        assert!(tip_lines(&actions)[3].starts_with("Hold "));
        // Without a click, a press of the same button picks it up.
        actions.click = None;
        assert_eq!(ends(&actions), [false, true, true, true]);
        assert!(tip_lines(&actions)[0].ends_with("to pick it up."));
        assert!(tip_lines(&Actions::default()).is_empty());
    }
}
