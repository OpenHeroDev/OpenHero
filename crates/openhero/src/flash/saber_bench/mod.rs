//! The lightsaber workbench: a window for building a hilt from the parts
//! in `data/saber-parts` and in addons (docs/SABERS.md). Without any, nothing
//! opens it.
//!
//! What the buttons do to the hilt is [`saber_parts::bench`]. This is the
//! window around it: [`stage`] draws the hilt in 3D and [`draw`] the rest.
//! Save puts the hilt in the character's `saber.txt` and on their body.

mod draw;
mod stage;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::prelude::*;
use bevy::ui::{ComputedNode, UiGlobalTransform};
use bevy::window::PrimaryWindow;
use flash_hud::custom_menu::{CustomMenuState, MenuAnchor, MenuSpec};
use saber_parts::bench::{Act, Bench, Tab};
use saber_parts::blade::{self, Colour};
use saber_parts::catalog::{self, Catalog};
use saber_parts::design::Design;
use viewer_bodies::Body;
use viewer_bodies::driven::WeaponFxAnchor;

use super::docks::{modern_window_dock_frac, modern_window_shell_spec_at};
use super::{GameUiFont, Overlay, built_saber, ui_theme};

/// The window's menu ID, which is also its entry in the menu bar.
pub(crate) const ID: &str = "openhero_saber_bench";
const SIZE: Vec2 = Vec2::new(1360.0, 840.0);
/// The share of the screen the window may take.
const MOST: f32 = 0.96;
/// The height the inside is laid out for.
const DESIGN_HEIGHT: f32 = 720.0;

pub(crate) fn shell_spec(saved_position: Option<[f32; 2]>) -> MenuSpec {
    modern_window_shell_spec_at(ID, "LIGHTSABER WORKBENCH", SIZE.to_array(), saved_position)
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
        fit(o);
    }
    super::custom_menus::toggle_builtin_menu(o, ID);
}

/// The window's size on a screen of this size.
fn window_size(stage: Vec2) -> Vec2 {
    SIZE * (stage * MOST / SIZE).min_element().min(1.0)
}

/// Sizes the window for the screen as it opens, and keeps one that was moved
/// on the screen.
fn fit(o: &mut Overlay) {
    let stage = super::sheet_ui::stage(o);
    let size = window_size(stage);
    let Some(spec) = o.windows.custom_spec_mut(ID) else {
        return;
    };
    let mut anchor = spec.anchor;
    if anchor.alignment == MenuAnchor::top_left(0.0, 0.0).alignment {
        let room = (stage - size).max(Vec2::ZERO);
        anchor = MenuAnchor::top_left(anchor.x.clamp(0.0, room.x), anchor.y.clamp(0.0, room.y));
    }
    if spec.size != size.to_array() || (spec.anchor.x, spec.anchor.y) != (anchor.x, anchor.y) {
        spec.size = size.to_array();
        spec.anchor = anchor;
        o.windows.set_custom_state(ID, CustomMenuState::Registered);
    }
}

/// What a click on the window does.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub(crate) enum Press {
    Bench(Act),
    /// A hilt picked at random.
    Random,
    Save,
    /// Back to the game's own hilt.
    Restore,
    Close,
}

/// The window's own node, and the picture of the hilt in it.
#[derive(Component)]
pub(crate) struct BenchRoot;
#[derive(Component)]
pub(crate) struct Viewport;

/// What the character carries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Hash)]
struct Carried {
    /// How many blades the lightsaber in their main hand has.
    blades: usize,
}

#[derive(Resource, Default)]
pub(crate) struct SaberBench {
    root: Option<Entity>,
    /// Whose hilt is on the workbench.
    of: String,
    bench: Option<Bench>,
    catalog: Arc<Catalog>,
    saved: Option<Design>,
    carried: Carried,
    /// The colour of the equipped saber's own crystal.
    own: stage::Glow,
    /// The last save, or why it failed.
    said: Option<Result<&'static str, String>>,
    stage: stage::Stage,
    turning: bool,
    /// Whether the gamepad was used last: the hints name its buttons.
    pad: bool,
    drawn: u64,
}

fn picked_glow(c: &Colour) -> stage::Glow {
    stage::Glow {
        colour: c.glow,
        dark: c.dark,
    }
}

/// About how a saber's own blade looks, from the name of its gradient and its
/// plain colour. The plain colour alone has no cyan, magenta or black.
fn own_glow(hue: Option<&str>, plain: &str) -> Option<stage::Glow> {
    use swtor_world::appearance::saber_colour_from_name as named;
    let hue = hue.unwrap_or_default();
    if let Some(colour) = blade::of_hue(hue) {
        return Some(picked_glow(colour));
    }
    Some(stage::Glow {
        colour: named(hue).or_else(|| named(plain))?,
        dark: ["BLK_", "BLACK"].iter().any(|of| hue.starts_with(of)),
    })
}

impl SaberBench {
    /// The blade to show: in the colour picked, else in the equipped saber's.
    fn glow(&self) -> Option<stage::Glow> {
        let bench = self.bench.as_ref().filter(|b| b.lit)?;
        Some(bench.colour.map_or(self.own, picked_glow))
    }

    /// Whether the hilt on the workbench differs from the one saved.
    fn unsaved(&self) -> bool {
        let Some(bench) = &self.bench else {
            return false;
        };
        let saved = self.saved.as_ref().and_then(|d| d.main_hand.as_ref());
        saved != Some(&bench.hilt(&self.catalog))
    }

    /// Puts the character's hilt on the workbench as it opens. One they left
    /// unsaved is still there.
    fn open(&mut self, of: String, catalog: Arc<Catalog>, carried: Carried) {
        let left = (self.of == of && self.unsaved())
            .then(|| self.bench.as_ref().map(|b| b.hilt(&self.catalog)))
            .flatten();
        self.saved = built_saber::load();
        let saved = self
            .saved
            .as_ref()
            .and_then(|d| d.main_hand.clone().or_else(|| d.off_hand.clone()));
        self.bench = match left.or(saved) {
            Some(hilt) => Bench::with(&catalog, &hilt),
            None => Bench::new(&catalog).map(|mut bench| {
                bench.act(&catalog, Act::Double(carried.blades == 2));
                bench
            }),
        };
        (self.of, self.catalog, self.carried) = (of, catalog, carried);
        self.said = None;
        self.drawn = 0;
    }

    fn save(&mut self) {
        let Some(bench) = &self.bench else { return };
        let design = design(self.saved.as_ref(), bench.hilt(&self.catalog), bench.double);
        self.said = Some(match built_saber::save(Some(&design)) {
            Ok(()) => {
                self.saved = Some(design);
                Ok("Saved")
            }
            Err(e) => Err(format!("Not saved: {e}")),
        });
    }

    fn restore(&mut self) {
        self.said = Some(match built_saber::save(None) {
            Ok(()) => {
                self.saved = None;
                Ok("You carry the game's own hilt again")
            }
            Err(e) => Err(format!("Not changed: {e}")),
        });
    }
}

/// The design to save for a hilt. Two single sabers are alike, unless the
/// character already has a different one for the off hand.
fn design(saved: Option<&Design>, hilt: saber_parts::design::Hilt, double: bool) -> Design {
    let own = saved.and_then(|d| {
        d.off_hand
            .clone()
            .filter(|off| d.main_hand.as_ref() != Some(off))
    });
    Design {
        off_hand: own.or_else(|| (!double).then(|| hilt.clone())),
        main_hand: Some(hilt),
    }
}

/// What the keyboard does on a tab.
fn key_press(tab: Tab, accents: bool, key: KeyCode) -> Option<Press> {
    use KeyCode as K;
    Some(Press::Bench(match key {
        K::ArrowUp => return arrow(tab, accents, 0, -1),
        K::ArrowDown => return arrow(tab, accents, 0, 1),
        K::ArrowLeft => return arrow(tab, accents, -1, 0),
        K::ArrowRight => return arrow(tab, accents, 1, 0),
        K::KeyQ => Act::TurnTab(-1),
        K::KeyE => Act::TurnTab(1),
        K::KeyZ => Act::TurnSection(-1),
        K::KeyX => Act::TurnSection(1),
        K::KeyB => Act::Blade,
        K::KeyC => Act::Connector,
        K::KeyR => return Some(Press::Random),
        K::KeyF => return Some(Press::Save),
        // The game does not see the keys while this window is open, so its
        // own Escape does not close it.
        K::Escape => return Some(Press::Close),
        _ => return None,
    }))
}

fn pad_press(tab: Tab, accents: bool, button: GamepadButton) -> Option<Press> {
    use GamepadButton as B;
    Some(Press::Bench(match button {
        B::DPadUp => return arrow(tab, accents, 0, -1),
        B::DPadDown => return arrow(tab, accents, 0, 1),
        B::DPadLeft => return arrow(tab, accents, -1, 0),
        B::DPadRight => return arrow(tab, accents, 1, 0),
        B::LeftTrigger => Act::TurnTab(-1),
        B::RightTrigger => Act::TurnTab(1),
        B::LeftTrigger2 => Act::TurnSection(-1),
        B::RightTrigger2 => Act::TurnSection(1),
        B::North => Act::Blade,
        B::LeftThumb => Act::Connector,
        B::West => return Some(Press::Random),
        B::South => return Some(Press::Save),
        B::East | B::Start => return Some(Press::Close),
        _ => return None,
    }))
}

/// The arrow keys and the d-pad: up and down go through the parts, and left
/// and right along the hilt. For the materials they pick the area and go
/// along the row, and for the blade along its colours.
fn arrow(tab: Tab, accents: bool, x: i32, y: i32) -> Option<Press> {
    Some(Press::Bench(match (tab, x, y) {
        (Tab::Parts, 0, y) => Act::TurnPart(y),
        (Tab::Parts, x, _) => Act::TurnSection(x),
        (Tab::Materials, 0, _) => Act::Accents(!accents),
        (Tab::Materials, x, _) => Act::TurnFinish(x),
        (Tab::Blade, 0, _) => return None,
        (Tab::Blade, x, _) => Act::TurnColour(x),
    }))
}

/// What the player's hands do this frame.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Hands<'w, 's> {
    keys: Res<'w, ButtonInput<KeyCode>>,
    mouse: Res<'w, ButtonInput<MouseButton>>,
    motion: Res<'w, AccumulatedMouseMotion>,
    wheel: Res<'w, AccumulatedMouseScroll>,
    pads: Query<'w, 's, &'static Gamepad>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    time: Res<'w, Time>,
}

type Pressed<'w, 's> = Query<'w, 's, (&'static Interaction, &'static Press), Changed<Interaction>>;

/// The window's nodes, and what is known of the character's weapon.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct World<'w, 's> {
    root: Query<'w, 's, (&'static mut Node, &'static mut Visibility), With<BenchRoot>>,
    buttons: Pressed<'w, 's>,
    viewport: Query<'w, 's, (&'static ComputedNode, &'static UiGlobalTransform), With<Viewport>>,
    blades: Blades<'w, 's>,
    parents: Query<'w, 's, &'static ChildOf>,
    bodies: Query<'w, 's, &'static Body>,
    install: Option<Res<'w, viewer::SharedInstall>>,
    ui_scale: Res<'w, UiScale>,
    font: Option<Res<'w, GameUiFont>>,
}

type Blades<'w, 's> = Query<'w, 's, (Entity, &'static WeaponFxAnchor)>;

/// The blades of the lightsaber in the player's main hand, and their colour.
fn carried(
    blades: &Blades,
    parents: &Query<&'static ChildOf>,
    bodies: &Query<&'static Body>,
) -> (Carried, stage::Glow) {
    let main = viewer_bodies::driven::hand_of("mainhand");
    let mut carried = Carried::default();
    let mut colour = None;
    // One body's only: while it is dressed again there can be two.
    let mut of = None;
    for (entity, blade) in blades {
        let body = parents
            .iter_ancestors(entity)
            .find(|e| bodies.get(*e).is_ok_and(|b| b.0 == viewer::PLAYER));
        if body.is_some() && blade.hand == main && *of.get_or_insert(body) == body {
            carried.blades += 1;
            colour = own_glow(blade.hue_name.as_deref(), &blade.weapon_color);
        }
    }
    let blue = stage::Glow {
        colour: [0.25, 0.45, 1.0],
        dark: false,
    };
    (carried, colour.unwrap_or(blue))
}

/// Runs the window: opens and closes it, does what is pressed, and draws it
/// again when what it shows has changed.
pub(super) fn update(
    mut commands: Commands,
    overlay: Option<ResMut<Overlay>>,
    game: Res<crate::Game>,
    mut state: ResMut<SaberBench>,
    mut world: World,
    hands: Hands,
    mut stores: stage::Stores,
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
        overlay.thread.set_custom_menu_visible(ID, false);
        overlay
            .windows
            .set_custom_state(ID, CustomMenuState::Hidden);
        open = false;
    }
    if !open {
        if let Some(root) = state.root.take() {
            commands.entity(root).despawn();
            state.stage.clear(&mut commands);
            state.turning = false;
            *last_place = None;
        }
        return;
    }
    let (Some(install), Ok(window)) = (world.install.as_deref(), hands.windows.single()) else {
        return;
    };
    let (carried, colour) = carried(&world.blades, &world.parents, &world.bodies);
    // A blade drawn in a picked colour does not tell the saber's own.
    let picked = state
        .saved
        .as_ref()
        .and_then(|d| d.main_hand.as_ref())
        .is_some_and(|h| h.blade.is_some());
    let own = picked
        .then(viewer_bodies::custom_saber::own_colour)
        .flatten()
        .and_then(|(hue, plain)| own_glow(hue.as_deref(), &plain));
    (state.carried, state.own) = (carried, own.unwrap_or(colour));
    let root = match state.root {
        Some(root) => root,
        None => {
            state.open(
                super::inventory_ui::seed_key(),
                viewer_bodies::custom_saber::catalog(&install.0),
                carried,
            );
            let root = draw::spawn_root(&mut commands);
            state.root = Some(root);
            root
        }
    };

    // A window of the game's that is on top hides the inside, which Bevy
    // draws over all of them.
    let place = (!overlay.modal_open())
        .then(|| modern_window_dock_frac(&overlay, ID))
        .flatten();
    let Ok((mut node, mut seen)) = world.root.get_mut(root) else {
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
    seen.set_if_neq(Visibility::Visible);

    // --- What the player does ---
    let mut presses = Vec::new();
    for (inter, press) in &world.buttons {
        if *inter == Interaction::Pressed {
            presses.push(*press);
        }
    }
    let clicked = !presses.is_empty();
    let (tab, accents) = state
        .bench
        .as_ref()
        .map_or((Tab::Parts, false), |b| (b.tab, b.accents));
    if !overlay.typing() {
        for key in hands.keys.get_just_pressed() {
            if let Some(press) = key_press(tab, accents, *key) {
                presses.push(press);
                state.pad = false;
            }
        }
        for pad in &hands.pads {
            for button in pad.digital().get_just_pressed() {
                if let Some(press) = pad_press(tab, accents, *button) {
                    presses.push(press);
                    state.pad = true;
                }
            }
        }
    }
    if hands.mouse.just_pressed(MouseButton::Left) {
        state.pad = false;
    }
    let over = |cursor: Vec2| {
        world
            .viewport
            .single()
            .is_ok_and(|(node, at)| node.contains_point(*at, cursor))
    };
    let over_stage = window.physical_cursor_position().is_some_and(over);
    if hands.mouse.just_pressed(MouseButton::Left) && over_stage && !clicked {
        state.turning = true;
    }
    if !hands.mouse.pressed(MouseButton::Left) {
        state.turning = false;
    }
    let mut turn = Vec2::ZERO;
    if state.turning {
        turn += hands.motion.delta * 0.01;
    }
    for pad in &hands.pads {
        let stick = pad.right_stick();
        if stick.length() > 0.2 {
            turn += Vec2::new(stick.x, -stick.y) * 2.5 * hands.time.delta_secs();
        }
    }
    state.stage.turn(tab, turn);
    let notch = hands.wheel.delta.y;
    if over_stage && notch != 0.0 {
        if tab == Tab::Parts {
            let by = if notch > 0.0 { -1 } else { 1 };
            presses.push(Press::Bench(Act::TurnPart(by)));
        } else {
            state.stage.zoom(notch.signum() * 0.1);
        }
    }

    for press in presses {
        crate::ui_sound::request("play_gui_interface_buttonclick");
        let act = match press {
            Press::Bench(act) => act,
            Press::Random => Act::Random(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos() as u64),
            ),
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
        if let Some(bench) = &mut state.bench {
            bench.act(&state.catalog, act);
        }
    }

    // --- What it shows ---
    let size = world.viewport.single().map(|(node, _)| node.size());
    if let (Some(bench), Ok(size)) = (&state.bench, size)
        && size.min_element() > 1.0
    {
        match bench.show(&state.catalog) {
            Ok(show) => state.stage.update(
                &mut commands,
                stage::Wanted {
                    show,
                    tab: bench.tab,
                    blade: state.glow(),
                },
                size.as_uvec2(),
                &state.catalog,
                &mut stores,
            ),
            Err(e) => state.stage.problem = Some(e),
        }
    }
    let shown = Vec2::new(window.width() * wide, window.height() * tall);
    let shown = shown / world.ui_scale.0.max(0.1);
    let view = draw::View {
        state,
        scale: (shown / Vec2::new(DESIGN_HEIGHT * 1.7, DESIGN_HEIGHT))
            .min_element()
            .clamp(0.45, 2.5),
        font: world.font.as_deref().and_then(|f| f.0.clone()),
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
