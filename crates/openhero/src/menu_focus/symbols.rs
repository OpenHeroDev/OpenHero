//! The buttons of the gamepad in use, as small drawings and as words.
//!
//! OpenHero draws them itself from circles, bars and letters. The hint bar
//! uses [`draw`], and a tooltip that names a button uses [`press_to`]. The
//! Xbox names are those of [`input::options::source_name`], which the key
//! binding page shows too.

use std::borrow::Cow;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use bevy::input::gamepad::Gamepad;
use bevy::prelude::*;
use input::{PadButton, Source};

pub(crate) use super::device::Role;
use super::nav::Dir;
use super::targets::{Actions, Axis};
use super::{MenuFocus, MenuFocusSet, MenuFocusSettings, Symbols};
use crate::flash::ui_theme;

/// The inside of a drawn button, and its rim.
const BODY: Color = Color::srgb(0.07, 0.09, 0.12);
const RIM: Color = Color::srgb(0.80, 0.87, 0.93);
const PLAIN: Color = ui_theme::TEXT_PRIMARY;
const GREEN: Color = Color::srgb(0.49, 0.83, 0.42);
const RED: Color = Color::srgb(0.96, 0.45, 0.42);
const BLUE: Color = Color::srgb(0.47, 0.70, 0.98);
const YELLOW: Color = Color::srgb(0.97, 0.80, 0.33);
const PINK: Color = Color::srgb(0.93, 0.60, 0.80);

/// Whose buttons are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Family {
    #[default]
    Xbox,
    PlayStation,
    Nintendo,
    SteamDeck,
}

/// One thing on the gamepad that a hint can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Symbol {
    Button(PadButton),
    /// The whole D-pad, or the half of it that runs along the axis.
    DPad(Option<Axis>),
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

/// Whose buttons a gamepad has, by its maker's USB number and its name. Steam
/// shows every gamepad to the game as one of its own, so on a Steam Deck that
/// one counts as the Deck's. A maker that copies the Xbox layout gets it.
fn family_of(vendor: Option<u16>, name: &str, on_deck: bool) -> Family {
    const SONY: u16 = 0x054c;
    const NINTENDO: u16 = 0x057e;
    const VALVE: u16 = 0x28de;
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

/// Steam sets this variable for the programs it starts on a Steam Deck.
fn on_steam_deck() -> bool {
    static ANSWER: OnceLock<bool> = OnceLock::new();
    *ANSWER.get_or_init(|| std::env::var("SteamDeck").is_ok_and(|v| v == "1"))
}

fn shown(setting: Symbols, detected: Family) -> Family {
    match setting {
        Symbols::Automatic => detected,
        Symbols::Xbox => Family::Xbox,
        Symbols::PlayStation => Family::PlayStation,
        Symbols::Nintendo => Family::Nintendo,
        Symbols::SteamDeck => Family::SteamDeck,
    }
}

/// Follows the gamepad that was used last.
fn choose(
    pads: Query<(Ref<Gamepad>, Option<&Name>)>,
    settings: Res<MenuFocusSettings>,
    focus: Res<MenuFocus>,
    mut symbols: ResMut<PadSymbols>,
) {
    let mut now = *symbols;
    let used = pads.iter().find(|(pad, _)| {
        pad.digital().get_just_pressed().next().is_some()
            // The only gamepad needs no press.
            || (pad.is_added() && pads.iter().count() == 1)
    });
    if let Some((pad, name)) = used {
        let name = name.map_or("", Name::as_str);
        now.detected = family_of(pad.vendor_id(), name, on_steam_deck());
    }
    now.family = shown(settings.symbols, now.detected);
    now.swap = settings.swap_a_and_b;
    symbols.set_if_neq(now);
    WORDS.store(pack(focus.is_shown(), now), Ordering::Relaxed);
}

// --- Words ----------------------------------------------------------------

/// What tooltips name, because the code that writes them has no access to
/// Bevy's resources: whether a gamepad is in use, A and B swapped, and the
/// family. It is 0, the mouse, until [`choose`] runs.
static WORDS: AtomicU8 = AtomicU8::new(0);

fn pack(pad: bool, symbols: PadSymbols) -> u8 {
    u8::from(pad) | u8::from(symbols.swap) << 1 | (symbols.family as u8) << 2
}

fn unpack(words: u8) -> (bool, PadSymbols) {
    let family = match words >> 2 {
        1 => Family::PlayStation,
        2 => Family::Nintendo,
        3 => Family::SteamDeck,
        _ => Family::Xbox,
    };
    let symbols = PadSymbols {
        family,
        swap: words & 2 != 0,
        detected: family,
    };
    (words & 1 != 0, symbols)
}

fn words() -> (bool, PadSymbols) {
    unpack(WORDS.load(Ordering::Relaxed))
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
    let symbols = words().1;
    let button = name(symbols.family, button_of(Role::Accept, symbols.swap));
    format!("Hold {button} and press the D-pad to pick it up.")
}

/// What a tooltip says about the gamepad for a target with these actions, one
/// sentence for each line.
pub(crate) fn tip_lines(actions: &Actions) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(click) = &actions.click {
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
    if actions.drag {
        out.push(hold_to_pick_up());
    }
    out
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
        (Family::Nintendo, P::LeftBumper) => "L",
        (Family::Nintendo, P::RightBumper) => "R",
        (Family::Nintendo, P::LeftTrigger) => "ZL",
        (Family::Nintendo, P::RightTrigger) => "ZR",
        (Family::Nintendo, P::Select) => "-",
        (Family::Nintendo, P::Start) => "+",
        (_, P::LeftStick) => "LS",
        (_, P::RightStick) => "RS",
        _ => return input::options::source_name(&Source::Pad(button)).into(),
    };
    own.into()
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
    /// Any other button: its name on a wide one.
    Wide(Cow<'static, str>),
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
            Look::Wide(name) => {
                to.spawn((
                    Node {
                        min_width: Val::Px(size * 1.3),
                        height: Val::Px(size * 0.86),
                        padding: UiRect::horizontal(Val::Px(size * 0.24)),
                        border: UiRect::all(Val::Px(line)),
                        border_radius: ui_theme::radius(size * 0.26),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        flex_shrink: 0.0,
                        ..default()
                    },
                    BackgroundColor(BODY),
                    BorderColor::all(RIM),
                ))
                .with_children(|b| _ = b.spawn(text(name, 0.52, PLAIN)));
            }
        },
        Symbol::RightStick => {
            // A stick from above: its cap inside the ring it moves in.
            to.spawn(disc(size, line, RIM.with_alpha(0.55)))
                .with_children(|b| {
                    b.spawn((
                        outline(size * 0.68, line, true, RIM),
                        BackgroundColor(ui_theme::PILL_BG),
                    ))
                    .with_children(|b| _ = b.spawn(text("R".into(), 0.44, PLAIN)));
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

    const FAMILIES: [Family; 4] = [
        Family::Xbox,
        Family::PlayStation,
        Family::Nintendo,
        Family::SteamDeck,
    ];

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
    fn the_setting_goes_before_the_gamepad() {
        let detected = Family::PlayStation;
        assert_eq!(shown(Symbols::Automatic, detected), Family::PlayStation);
        assert_eq!(shown(Symbols::Xbox, detected), Family::Xbox);
        assert_eq!(shown(Symbols::Nintendo, detected), Family::Nintendo);
        assert_eq!(shown(Symbols::SteamDeck, detected), Family::SteamDeck);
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
        for family in FAMILIES {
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
        for family in FAMILIES {
            for (pad, swap) in [(false, false), (true, false), (false, true), (true, true)] {
                let symbols = PadSymbols {
                    family,
                    swap,
                    detected: family,
                };
                assert_eq!(unpack(pack(pad, symbols)), (pad, symbols));
            }
        }
    }

    #[test]
    fn every_symbol_is_drawn_and_takes_no_mouse() {
        let mut app = App::new();
        app.add_systems(Startup, |mut commands: Commands| {
            for family in FAMILIES {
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
                    draw(to, family, Symbol::RightStick, 20.0, None);
                    draw(to, family, Symbol::DPad(Some(Axis::Down)), 20.0, None);
                });
            }
        });
        app.update();
        let world = app.world_mut();
        let mut roots = world.query_filtered::<&Children, Without<ChildOf>>();
        let counts: Vec<usize> = roots.iter(world).map(|c| c.len()).collect();
        assert_eq!(counts, [8; 4]);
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
            let has = |end: &&str| lines.iter().filter(|l| l.ends_with(**end)).count() == 1;
            ends.iter().map(has).collect()
        };
        assert_eq!(ends(&actions), [true, false, true, true]);
        assert_eq!(tip_lines(&actions).len(), 3);
        actions.second = Some("Equip".into());
        assert_eq!(ends(&actions), [true; 4]);
        assert!(tip_lines(&Actions::default()).is_empty());
    }
}
