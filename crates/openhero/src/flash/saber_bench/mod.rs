//! The lightsaber workbench: a window for building a hilt from the parts
//! in `data/saber-parts` and in addons (docs/SABERS.md). Without any, nothing
//! opens it.
//!
//! What the buttons do to the hilt is [`saber_parts::bench`]. This is the
//! window around it: [`stage`] draws the hilt in 3D, [`colours`] reads the
//! blade colours from the install, [`grid`] makes the grid behind the hilt, and
//! [`draw`] draws the rest. Save puts the hilt in the character's `saber.txt`
//! and on their body.
//!
//! The window can also show the lightsaber the character has equipped, as
//! their body wears it, in place of the hilt on the workbench.

mod colours;
mod draw;
mod grid;
mod stage;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::ui::{ComputedNode, UiGlobalTransform};
use bevy::window::PrimaryWindow;
use input::options::WantedSize;
use openhero_state::MenuPadGate;
use saber_parts::bench::{Act, Bench, Look, Tab};
use saber_parts::catalog::{self, Catalog};
use saber_parts::design::Design;
use saber_parts::hands::{Hands, Side};
use viewer_bodies::TestBodyBuilder;
use viewer_bodies::custom_saber::{self, Blades, WornSaber};

use super::docks::{modern_window_dock_frac, rust_frame_spec_at};
use super::size_bar::SizeRange;
use super::window_frame::{RustFrameChrome, RustFrameSpec, RustWindowFrames, steady};
use super::{GameUiFont, GameUiFontBold, Overlay, built_saber, ui_theme};
use crate::menu_focus::{MenuDevice, MenuFocus, MenuHand, symbols};

/// The window's menu ID, which is also its entry in the menu bar.
pub(crate) const ID: &str = "openhero_saber_bench";
const SIZE: Vec2 = Vec2::new(1360.0, 840.0);
/// The share of the screen the window may take.
const MOST: f32 = 0.96;
/// The least of its full size that the window shrinks to.
const SMALLEST: f32 = 0.6;
/// The height the inside is laid out for.
const DESIGN_HEIGHT: f32 = 720.0;

pub(crate) fn frame_spec(saved_position: Option<[f32; 2]>) -> RustFrameSpec {
    rust_frame_spec_at(
        ID,
        "LIGHTSABER WORKBENCH",
        RustFrameChrome::DockedPanel,
        SIZE.to_array(),
        saved_position,
    )
}

pub(crate) fn is_open(o: &Overlay) -> bool {
    o.windows.is_open(ID)
}

/// Whether the window takes the keys and the gamepad from the game. Behind a
/// window that is on top of everything it does not: Escape must close that.
pub(crate) fn takes_keys(o: &Overlay) -> bool {
    is_open(o) && !o.modal_open()
}

/// Whether there is a folder of parts, OpenHero's own or an addon's.
pub(crate) fn has_parts() -> bool {
    if catalog::built_in().is_some() {
        return true;
    }
    let (Some(addons), Some(profile)) = (
        tor_vfs::overrides::default_dir(),
        tor_vfs::profile::default_path(),
    ) else {
        return false;
    };
    let (profile, _) = tor_vfs::profile::Profile::load(&profile);
    tor_vfs::package::scan(&addons, &profile)
        .packages
        .iter()
        .any(|p| p.dir.join(catalog::FOLDER).is_dir())
}

/// Opens or closes the window. It takes the place of the character sheet and
/// the wardrobe, which are as large.
pub(super) fn toggle(o: &mut Overlay) {
    if !is_open(o) {
        super::sheet_ui::set_open(o, super::sheet_ui::Which::Character, false);
        super::sheet_ui::set_open(o, super::sheet_ui::Which::Inventory, false);
        if o.windows.is_open(super::wardrobe_ui::WARDROBE_ID) {
            super::custom_menus::toggle_builtin_menu(o, super::wardrobe_ui::WARDROBE_ID);
        }
        super::custom_menus::register_builtins(o);
    }
    super::custom_menus::toggle_builtin_menu(o, ID);
}

/// The window's size on a screen of this size, and what its size bar goes over.
fn window_size(stage: Vec2, wanted: WantedSize) -> (Vec2, SizeRange) {
    let room = (stage * MOST / SIZE).min_element();
    let range = SizeRange::new(wanted, 1.0, room, SMALLEST);
    (SIZE * range.pixels(), range)
}

/// Sizes the window for the screen.
fn fit(rust_frames: &mut RustWindowFrames, stage: Vec2, wanted: WantedSize) {
    let (size, range) = window_size(stage, wanted);
    rust_frames.fit(ID, size, range, stage);
}

/// What a click on the window does.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub(crate) enum Press {
    Bench(Act),
    /// Shows the hilt of one hand, or gives both hands the one shown.
    Hand(Side),
    TurnHand(i32),
    /// Shows the equipped lightsaber, or the hilt on the workbench again.
    Equipped,
    /// A hilt picked at random.
    Random,
    Save,
    /// Back to the game's own hilt, for the hand or the hands shown.
    Restore,
    Close,
}

/// The scale of the window's inside. `place` is where the inside is on the
/// screen, in fractions of it: left, top, right, bottom. It stays the same while
/// the window moves.
fn inside_scale([left, top, right, bottom]: [f32; 4], screen: Vec2, ui_scale: f32) -> f32 {
    let shown = Vec2::new(right - left, bottom - top) * screen / ui_scale.max(0.1);
    let scale = (shown / Vec2::new(DESIGN_HEIGHT * 1.7, DESIGN_HEIGHT)).min_element();
    steady(scale.clamp(0.45, 2.5))
}

/// The window's own node, the panel that the tabs stand on, and the picture of
/// the hilt in that panel.
#[derive(Component)]
pub(crate) struct BenchRoot;
#[derive(Component, Clone)]
pub(crate) struct Page;
#[derive(Component, Clone)]
pub(crate) struct Viewport;

/// What the character carries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Hash)]
struct Carried {
    /// How many blades the weapon in their main hand has.
    main: usize,
    /// The same for their off hand.
    off: usize,
}

#[derive(Resource, Default)]
pub(crate) struct SaberBench {
    root: Option<Entity>,
    /// Whose hilt is on the workbench.
    of: String,
    hands: Option<Hands>,
    catalog: Arc<Catalog>,
    saved: Option<Design>,
    carried: Carried,
    /// The weapons equipped in the main and the off hand, without a built
    /// hilt over them.
    worn: [Option<Arc<WornSaber>>; 2],
    /// What `worn` was read from.
    worn_from: Option<String>,
    /// When to look next whether that has changed, in seconds.
    look_again: f32,
    /// Whether the equipped lightsaber is shown.
    equipped: bool,
    colours: colours::Colours,
    /// The last save, or why it failed.
    said: Option<Result<&'static str, String>>,
    stage: stage::Stage,
    /// The grid behind the hilt.
    grid: grid::Grid,
    turning: bool,
    /// Whether the gamepad was used last: the hints name its buttons.
    pad: bool,
    drawn: u64,
}

impl SaberBench {
    fn off_hand(&self) -> bool {
        self.hands.as_ref().is_some_and(|h| h.side() == Side::Off)
    }

    /// The weapon with a blade in the hand that is shown. With both hands
    /// picked that is the main hand.
    fn in_hand(&self) -> Option<&Arc<WornSaber>> {
        self.worn[usize::from(self.off_hand())].as_ref()
    }

    /// The equipped lightsaber to show, or why there is none.
    fn worn(&self) -> Result<&Arc<WornSaber>, &'static str> {
        let saber = self.in_hand().filter(|w| w.lightsaber);
        saber.ok_or(if self.off_hand() {
            "You do not have a lightsaber equipped in your off hand."
        } else {
            "You do not have a lightsaber equipped."
        })
    }

    /// What goes on the stage, and the blades that are lit on it. `None` when
    /// there is no lightsaber to show.
    fn wanted(
        &self,
        install: Option<&tor_vfs::Install>,
    ) -> Result<Option<(stage::Wanted, Option<Blades>)>, String> {
        let Some(bench) = self.hands.as_ref().map(Hands::bench) else {
            return Ok(None);
        };
        if self.equipped {
            return Ok(self.worn().ok().map(|saber| {
                let wanted = stage::Wanted {
                    subject: stage::Subject::Worn(saber.clone()),
                    apart: false,
                    whole: bench.lit,
                };
                (wanted, bench.lit.then(|| saber.blades.clone()))
            }));
        }
        let show = bench.show(&self.catalog)?;
        let blades = bench.lit.then(|| {
            let mut hilt = bench.hilt(&self.catalog);
            if let Some(install) = install {
                custom_saber::drop_missing(install, &mut hilt);
            }
            let worn = self.worn().ok().map(|w| &**w);
            custom_saber::built_blades(&hilt, &show.blades, worn, self.off_hand())
        });
        let wanted = stage::Wanted {
            subject: stage::Subject::Built(show),
            apart: bench.tab == Tab::Parts,
            whole: bench.tab == Tab::Blade,
        };
        Ok(Some((wanted, blades)))
    }

    /// Offers the colours of the install's crystals, once they are read.
    fn take_colours(&mut self) {
        if let Some(colours) = self.colours.known()
            && !Arc::ptr_eq(colours, &self.catalog.colours)
        {
            let mut catalog = (*self.catalog).clone();
            catalog.colours = colours.clone();
            self.catalog = Arc::new(catalog);
        }
    }

    /// What a press does while the equipped lightsaber is shown. The hilt on
    /// the workbench is not in sight then, so nothing changes it, and the tabs
    /// lead back to it.
    fn press_equipped(&mut self, press: Press) -> Option<Press> {
        match press {
            Press::Bench(Act::Blade)
            | Press::Hand(_)
            | Press::TurnHand(_)
            | Press::Equipped
            | Press::Close => Some(press),
            Press::Bench(Act::Tab(_)) => {
                self.equipped = false;
                Some(press)
            }
            Press::Bench(Act::TurnTab(_)) => {
                self.equipped = false;
                None
            }
            _ => None,
        }
    }

    /// Whether what is on the workbench differs from what is saved.
    fn unsaved(&self) -> bool {
        let saved = self.saved.as_ref();
        let hands = self.hands.as_ref();
        hands.is_some_and(|h| h.unsaved(&self.catalog, saved))
    }

    /// Puts the character's hilts on the workbench as it opens. What they
    /// changed and did not save is still there.
    fn open(&mut self, of: String, catalog: Arc<Catalog>, carried: Carried) {
        let left = self.hands.take().filter(|h| self.of == of && h.changed());
        self.saved = built_saber::load();
        self.hands = left
            .and_then(|h| h.again(&self.catalog, &catalog))
            .or_else(|| Hands::open(&catalog, self.saved.as_ref(), carried.main == 2));
        (self.of, self.catalog, self.carried) = (of, catalog, carried);
        self.take_colours();
        self.equipped = false;
        self.said = None;
        self.drawn = 0;
    }

    fn save(&mut self) {
        let Some(hands) = &mut self.hands else { return };
        let design = hands.design(&self.catalog, self.saved.as_ref());
        self.said = Some(match built_saber::save(Some(&design)) {
            Ok(()) => {
                self.saved = Some(design);
                hands.mark_saved();
                Ok("Saved")
            }
            Err(e) => Err(format!("Not saved: {e}")),
        });
    }

    fn restore(&mut self) {
        let Some(hands) = &mut self.hands else { return };
        let left = hands.without(self.saved.as_ref());
        self.said = Some(match built_saber::save(left.as_ref()) {
            Ok(()) => {
                self.saved = left;
                hands.mark_restored();
                Ok("You carry the game's own hilt again")
            }
            Err(e) => Err(format!("Not changed: {e}")),
        });
    }
}

/// What is open on the workbench, which decides what the arrow keys do.
#[derive(Debug, Clone, Copy, PartialEq)]
struct At {
    tab: Tab,
    look: Look,
    accents: bool,
}

impl At {
    fn of(bench: &Bench) -> At {
        At {
            tab: bench.tab,
            look: bench.look,
            accents: bench.accents,
        }
    }
}

/// What the keyboard does there.
fn key_press(at: At, key: KeyCode) -> Option<Press> {
    use KeyCode as K;
    Some(Press::Bench(match key {
        K::ArrowUp => return arrow(at, 0, -1),
        K::ArrowDown => return arrow(at, 0, 1),
        K::ArrowLeft => return arrow(at, -1, 0),
        K::ArrowRight => return arrow(at, 1, 0),
        K::KeyQ => Act::TurnTab(-1),
        K::KeyE => Act::TurnTab(1),
        K::KeyZ => Act::TurnSection(-1),
        K::KeyX => Act::TurnSection(1),
        K::KeyB => Act::Blade,
        K::KeyC => Act::Connector,
        K::KeyH => return Some(Press::TurnHand(1)),
        K::KeyV => return Some(Press::Equipped),
        K::KeyR => return Some(Press::Random),
        K::KeyF => return Some(Press::Save),
        // The game does not see the keys while this window is open, so its
        // own Escape does not close it.
        K::Escape => return Some(Press::Close),
        _ => return None,
    }))
}

fn pad_press(at: At, button: GamepadButton) -> Option<Press> {
    use GamepadButton as B;
    Some(Press::Bench(match button {
        B::DPadUp => return arrow(at, 0, -1),
        B::DPadDown => return arrow(at, 0, 1),
        B::DPadLeft => return arrow(at, -1, 0),
        B::DPadRight => return arrow(at, 1, 0),
        B::LeftTrigger => Act::TurnTab(-1),
        B::RightTrigger => Act::TurnTab(1),
        B::LeftTrigger2 => Act::TurnSection(-1),
        B::RightTrigger2 => Act::TurnSection(1),
        B::North => Act::Blade,
        B::LeftThumb => Act::Connector,
        B::RightThumb => return Some(Press::TurnHand(1)),
        B::Select => return Some(Press::Equipped),
        B::West => return Some(Press::Random),
        B::South => return Some(Press::Save),
        B::East | B::Start => return Some(Press::Close),
        _ => return None,
    }))
}

/// The arrow keys and the d-pad: up and down go through the parts, and left
/// and right along the hilt. For the materials they pick the area and go
/// along the row. For the blade left and right go through its colours, effects
/// or tunings. Up and down go from one of those three to the next, but in the
/// rows of colours they go to the row above or below.
fn arrow(at: At, x: i32, y: i32) -> Option<Press> {
    Some(Press::Bench(match (at.tab, x, y) {
        (Tab::Parts, 0, y) => Act::TurnPart(y),
        (Tab::Parts, x, _) => Act::TurnSection(x),
        (Tab::Materials, 0, _) => Act::Accents(!at.accents),
        (Tab::Materials, x, _) => Act::TurnFinish(x),
        (Tab::Blade, 0, y) if at.look == Look::Colour => Act::LookRow(y * draw::IN_ROW as i32),
        (Tab::Blade, 0, y) => Act::TurnSection(y),
        (Tab::Blade, x, _) => Act::TurnLook(x),
    }))
}

/// What the player's hands do this frame.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Controls<'w, 's> {
    keys: Res<'w, ButtonInput<KeyCode>>,
    hand: MenuHand<'w, 's>,
    motion: Res<'w, AccumulatedMouseMotion>,
    pads: Query<'w, 's, &'static Gamepad>,
    /// Tells when a question or another menu has the gamepad.
    gate: Option<Res<'w, MenuPadGate>>,
    focus: Option<Res<'w, MenuFocus>>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    time: Res<'w, Time>,
}

impl Controls<'_, '_> {
    /// The gamepads, while no menu has their presses. The window reads them
    /// with its own code, because it has a button for every main action.
    fn own_pads(&self) -> impl Iterator<Item = &Gamepad> {
        let taken = self.gate.as_deref().is_some_and(|g| g.menus_had_presses());
        self.pads.iter().filter(move |_| !taken)
    }

    /// Whether the player opened the window with the gamepad.
    fn on_pad(&self) -> bool {
        let focus = self.focus.as_deref();
        focus.is_some_and(|f| f.device() == MenuDevice::Pad)
    }
}

type Pressed<'w, 's> = Query<'w, 's, (&'static Interaction, &'static Press), Changed<Interaction>>;

/// The window's nodes, and what is known of the character's weapon.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct World<'w, 's> {
    root: Query<
        'w,
        's,
        (
            &'static mut Node,
            &'static mut Visibility,
            &'static mut GlobalZIndex,
        ),
        With<BenchRoot>,
    >,
    buttons: Pressed<'w, 's>,
    viewport: Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform), With<Viewport>>,
    /// The game's records, and the textures bodies are dressed with.
    builder: Option<ResMut<'w, TestBodyBuilder>>,
    ui_scale: Res<'w, UiScale>,
    font: Option<Res<'w, GameUiFont>>,
    bold: Option<Res<'w, GameUiFontBold>>,
}

impl SaberBench {
    /// Reads the weapons the character has equipped when they are others than
    /// before, and starts reading the colours.
    fn read_worn(
        &mut self,
        builder: &mut TestBodyBuilder,
        loadout: Option<&str>,
        now: f32,
        stores: &mut stage::Stores,
    ) {
        let Some(install) = &stores.install else {
            return;
        };
        self.colours.ask(&install.0, &builder.catalog);
        if now < self.look_again {
            return;
        }
        self.look_again = now + 1.0;
        let from = custom_saber::worn_weapons(&install.0, &builder.catalog, loadout);
        if from == self.worn_from {
            return;
        }
        let read = from.as_deref().map(|record| {
            custom_saber::worn_sabers(
                &install.0,
                &builder.catalog,
                record,
                &mut builder.library,
                &mut stores.meshes,
                &mut stores.materials,
                &mut stores.images,
            )
        });
        self.worn = read.unwrap_or_default().map(|w| w.map(Arc::new));
        self.worn_from = from;
        let [main, off] = [0, 1].map(|i| self.worn[i].as_ref().map_or(0, |w| w.count()));
        self.carried = Carried { main, off };
    }
}

/// Runs the window: opens and closes it, does what is pressed, and draws it
/// again when what it shows has changed.
pub(super) fn update(
    mut commands: Commands,
    overlay: Option<ResMut<Overlay>>,
    game: Res<crate::Game>,
    mut state: ResMut<SaberBench>,
    mut world: World,
    controls: Controls,
    mut stores: stage::Stores,
    mut rust_frames: ResMut<RustWindowFrames>,
    mut last_place: Local<Option<[f32; 4]>>,
) {
    let Some(mut overlay) = overlay else { return };
    let state = &mut *state;
    let mut open = is_open(&overlay);
    if open
        && (!overlay.shown
            || overlay.char_sheet_open
            || overlay.inventory_open
            || overlay.windows.is_open(super::wardrobe_ui::WARDROBE_ID)
            || game.talk.is_some()
            || game.creating
            || crate::ccs::active()
            || crate::charselect::active())
    {
        overlay.windows.set_open(ID, false);
        rust_frames.close(ID);
        open = false;
    }
    if !open {
        if let Some(root) = state.root.take() {
            commands.entity(root).despawn();
            state.stage.clear(&mut commands);
            state.grid = Default::default();
            state.turning = false;
            // Its meshes are only for this window.
            (state.worn, state.worn_from, state.look_again) = Default::default();
            *last_place = None;
        }
        return;
    }
    let Ok(window) = controls.windows.single() else {
        return;
    };
    let stage = Vec2::new(window.width().max(1.0), window.height().max(1.0));
    fit(&mut rust_frames, stage, game.menu.window_size(ID));
    if let Some(builder) = world.builder.as_deref_mut() {
        let loadout = game.player_weapons.as_deref();
        let now = controls.time.elapsed_secs();
        state.read_worn(builder, loadout, now, &mut stores);
    }
    if state.colours.arrived(&mut stores.images) {
        state.take_colours();
    }
    let root = match state.root {
        Some(root) => root,
        None => {
            let Some(install) = &stores.install else {
                return;
            };
            let catalog = custom_saber::catalog(&install.0);
            state.open(super::inventory_ui::seed_key(), catalog, state.carried);
            state.pad = controls.on_pad();
            let root = draw::spawn_root(&mut commands);
            state.root = Some(root);
            root
        }
    };

    // A window of the game's that is on top hides the inside, which Bevy
    // draws over all of them.
    let place = (!overlay.modal_open())
        .then(|| modern_window_dock_frac(&rust_frames, stage, ID))
        .flatten();
    let Ok((mut node, mut seen, mut z)) = world.root.get_mut(root) else {
        return;
    };
    let Some(place_arr) = place else {
        seen.set_if_neq(Visibility::Hidden);
        state.turning = false;
        return;
    };
    let [left, top, right, bottom] = place_arr;
    let (wide, tall) = ((right - left).max(0.001), (bottom - top).max(0.001));
    if *last_place != Some(place_arr) {
        *last_place = Some(place_arr);
        node.left = Val::Percent(left * 100.0);
        node.top = Val::Percent(top * 100.0);
        node.width = Val::Percent(wide * 100.0);
        node.height = Val::Percent(tall * 100.0);
    }
    z.set_if_neq(GlobalZIndex(rust_frames.content_z_index(ID)));
    seen.set_if_neq(Visibility::Visible);

    // --- What the player does ---
    let mut presses = Vec::new();
    for (inter, press) in &world.buttons {
        if *inter == Interaction::Pressed {
            presses.push(*press);
        }
    }
    let clicked = !presses.is_empty();
    let at = state.hands.as_ref().map(|h| At::of(h.bench()));
    let at = at.unwrap_or(At {
        tab: Tab::Parts,
        look: Look::Colour,
        accents: false,
    });
    let apart = at.tab == Tab::Parts && !state.equipped;
    if !overlay.typing() {
        for key in controls.keys.get_just_pressed() {
            if let Some(press) = key_press(at, *key) {
                presses.push(press);
                state.pad = false;
            }
        }
        for button in openhero_state::ButtonChanges::read(controls.own_pads()).down {
            if let Some(press) = pad_press(at, button) {
                presses.push(press);
                state.pad = true;
            }
        }
    }
    if controls.hand.just_pressed(MouseButton::Left) {
        state.pad = false;
    }
    let over = |cursor: Vec2| {
        world
            .viewport
            .single()
            .is_ok_and(|(node, at)| node.contains_point(*at, cursor))
    };
    let over_stage = controls.hand.cursor_physical().is_some_and(over);
    if controls.hand.just_pressed(MouseButton::Left) && over_stage && !clicked {
        state.turning = true;
    }
    if !controls.hand.pressed(MouseButton::Left) {
        state.turning = false;
    }
    let mut turn = Vec2::ZERO;
    if state.turning {
        turn += controls.motion.delta * 0.01;
    }
    for pad in controls.own_pads() {
        let stick = pad.right_stick();
        if stick.length() > 0.2 {
            turn += Vec2::new(stick.x, -stick.y) * 2.5 * controls.time.delta_secs();
        }
    }
    state.stage.turn(apart, turn);
    let notch = controls.hand.scroll().delta.y;
    if over_stage && notch != 0.0 {
        if apart {
            let by = if notch > 0.0 { -1 } else { 1 };
            presses.push(Press::Bench(Act::TurnPart(by)));
        } else {
            state.stage.zoom(notch.signum() * 0.1);
        }
    }

    for press in presses {
        let press = if state.equipped {
            state.press_equipped(press)
        } else {
            Some(press)
        };
        let Some(press) = press else { continue };
        crate::ui_sound::request("play_gui_interface_buttonclick");
        let act = match press {
            Press::Bench(act) => act,
            Press::Random => Act::Random(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos() as u64),
            ),
            Press::Hand(_) | Press::TurnHand(_) => {
                state.said = None;
                if let Some(hands) = &mut state.hands {
                    match press {
                        Press::Hand(side) => hands.pick(&state.catalog, side),
                        Press::TurnHand(by) => hands.turn(&state.catalog, by),
                        _ => {}
                    }
                }
                continue;
            }
            Press::Equipped => {
                state.said = None;
                state.equipped = !state.equipped;
                continue;
            }
            Press::Save => {
                state.save();
                continue;
            }
            Press::Restore => {
                state.restore();
                continue;
            }
            Press::Close => {
                toggle(&mut overlay);
                return;
            }
        };
        state.said = None;
        if let Some(hands) = &mut state.hands {
            hands.act(&state.catalog, act);
        }
    }

    // --- What it shows ---
    let scale = inside_scale(place_arr, stage, world.ui_scale.0);
    let area = world.viewport.single();
    if let Ok((size, to_logical)) = area.map(|(node, _)| (node.size(), node.inverse_scale_factor))
        && size.min_element() > 1.0
    {
        // A layout unit in the pixels of the screen.
        let unit = scale / to_logical.max(0.01);
        state.grid.fit(&mut stores.images, size.as_uvec2(), unit);
        let install = stores.install.as_ref().map(|i| i.0.clone());
        match state.wanted(install.as_deref()) {
            Ok(Some((wanted, blades))) => state.stage.update(
                &mut commands,
                wanted,
                blades,
                size.as_uvec2(),
                &state.catalog,
                &mut stores,
            ),
            // There is nothing to show, and so nothing to light.
            Ok(None) => state.stage.put_out(&mut commands),
            Err(e) => state.stage.problem = Some(e),
        }
    }
    let view = draw::View {
        state,
        family: symbols::family_in_words(),
        scale,
        font: world.font.as_deref().and_then(|f| f.0.clone()),
        bold: world.bold.as_deref().and_then(|f| f.0.clone()),
    };
    let now = view.fingerprint();
    if state.drawn != now {
        commands
            .entity(root)
            .despawn_children()
            .with_children(|to| view.draw(to));
        state.drawn = now;
    }
}
