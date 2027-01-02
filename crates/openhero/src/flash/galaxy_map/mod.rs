//! SWTOR's galaxy map, drawn by OpenHero.
//!
//! The window plays the clips of the game's own movies, but none of their
//! code runs. `galaxy_map_ui` decides when it is open and what it shows, and
//! this module keeps the window itself: it loads the movies, runs the window
//! at the movies' frame rate, and hands each new picture to `render`.
//!
//! The parts, from the files to the screen:
//!
//! - `movie` reads the clips, shapes and pictures of the movies.
//! - `stage` holds the clips that are on the map, as Flash's stage does.
//! - `text` lays out and draws the words, and `strings` has them.
//! - `widgets`, `galaxy` and `planet` are the window and its two views.
//! - `render` draws the window's list on the graphics card.
//! - `types` has what these parts and the host hand to each other.

mod galaxy;
// The shared controls in `retail_ui` are drawn with these four as well.
pub(super) mod movie;
mod planet;
pub(super) mod render;
pub(super) mod stage;
mod strings;
pub(super) mod text;
pub(super) mod types;
mod widgets;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use bevy::window::PrimaryWindow;

pub(super) use galaxy::GalaxyWindow;
pub(crate) use galaxy::{MapTarget, MapTargetId, MapTargetKind, MapView};
use movie::Library;
#[cfg(test)]
pub(super) use render::draw_to_pixels;
use render::{MapRenderPlugin, MapSurface};
use strings::MapStrings;
use text::Fonts;
use types::{DrawList, MapData, MapInput, Pixels};
use widgets::PictureSource;

use super::{FlashSet, Overlay, galaxy_map_ui};

/// The movies the window is made of. The others are read because these import
/// from them. Every place in the game's table names the second one for its
/// close view.
const MOVIES: [&str; 2] = ["bwaui_galaxymap", "bwaui_gmpoi_test"];

/// The movies' frame rate. The window moves only at this rate, as in SWTOR.
const FRAMES_A_SECOND: f64 = 30.0;
/// The most frames the window catches up on at once. After a longer pause it
/// goes on from where it was.
const MOST_FRAMES: u32 = 3;

/// How long an area has to be on the screen before the map is loaded ahead of
/// time, in seconds. The game still has its own work to do before that.
const IDLE: f32 = 5.0;

/// The size of the picture of a place, in pixels.
const PLACE_PICTURE: u32 = 1024;

/// Draws the galaxy map and keeps its window.
pub(super) struct GalaxyMapPlugin;

impl Plugin for GalaxyMapPlugin {
    fn build(&self, app: &mut App) {
        // The shared controls draw with the same code and can come first.
        if !app.is_plugin_added::<MapRenderPlugin>() {
            app.add_plugins(MapRenderPlugin);
        }
        app.init_resource::<MapWindow>().add_systems(
            Update,
            (
                load_when_idle.run_if(|map: Res<MapWindow>| !map.warm),
                finish_loading.run_if(|map: Res<MapWindow>| map.reading.is_some()),
                run.after(galaxy_map_ui::drive),
            )
                .in_set(FlashSet),
        );
    }
}

/// What every window is made from. It is read once.
struct Parts {
    game: Arc<flash_hud::GameData>,
    library: Arc<Library>,
    fonts: Arc<Fonts>,
    strings: MapStrings,
}

impl Parts {
    /// Reads the movies, the font and the words. It takes a while, so it runs
    /// on a worker.
    fn read(install: Arc<tor_vfs::Install>) -> Result<Self, String> {
        let game = flash_hud::GameData::from_install(install);
        let library = Library::load(&|name| game.movie(name), &MOVIES);
        if let Some(name) = MOVIES.iter().find(|name| library.root(name).is_none()) {
            return Err(format!("{name} could not be read"));
        }
        let fonts = game
            .font_library_arc()
            .ok_or_else(|| "the font library is missing".to_string())
            .and_then(|bytes| Fonts::read(&bytes))?;
        let strings = MapStrings::read(&game);
        game.clear_startup_caches();
        Ok(Self {
            game,
            library: Arc::new(library),
            fonts: Arc::new(fonts),
            strings,
        })
    }

    fn window(&self, seed: u64) -> GalaxyWindow {
        GalaxyWindow::new(
            self.library.clone(),
            self.fonts.clone(),
            self.strings.clone(),
            pictures(self.game.clone()),
            seed,
        )
    }
}

/// The pictures that are not part of the movies: those of the places, and the
/// small ones in tooltips. Each is decoded once for each window.
fn pictures(game: Arc<flash_hud::GameData>) -> PictureSource {
    let known: Mutex<HashMap<String, Option<Arc<Pixels>>>> = Mutex::default();
    Arc::new(move |name| {
        let mut known = known.lock().ok()?;
        if let Some(found) = known.get(name) {
            return found.clone();
        }
        let address = address(name);
        // Without a size the picture would be shrunk to that of an icon.
        let image = game.image_detail(&address).or_else(|| game.image(&address));
        let made = image.map(|image| {
            Arc::new(Pixels {
                key: movie::pixels_key(),
                width: image.width,
                height: image.height,
                rgba: image.rgba.clone(),
            })
        });
        known.insert(name.to_string(), made.clone());
        made
    })
}

/// The address of a picture with the size it is drawn at. The picture of a
/// place has one size, whatever its file has.
fn address(name: &str) -> String {
    if name.starts_with("img://gfx/galaxymap/") && name.ends_with(".dds") {
        format!("{name}:{PLACE_PICTURE},{PLACE_PICTURE}")
    } else if name.ends_with("/tooltip_hdiv.dds") {
        // The line across a tooltip is long and thin.
        format!("{name}:160,4")
    } else {
        name.to_string()
    }
}

/// Whether the map's movies can be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kit {
    Ready,
    Reading,
    /// They could not be read.
    Missing,
}

/// The galaxy map while it is open, and what it is made from.
#[derive(Resource, Default)]
pub(crate) struct MapWindow {
    parts: Option<Parts>,
    reading: Option<Task<Result<Parts, String>>>,
    missing: bool,
    /// Loading has begun, or is not needed.
    warm: bool,
    /// The window. It exists only while the map is open, so every opening
    /// starts afresh, as in SWTOR.
    window: Option<GalaxyWindow>,
    data: Option<Arc<MapData>>,
    size: UVec2,
    /// The part of a frame that has passed since the last one.
    behind: f64,
    /// The window has not been drawn since it opened or changed its size.
    undrawn: bool,
}

impl MapWindow {
    pub(crate) fn is_open(&self) -> bool {
        self.window.is_some()
    }

    /// Hands a movement or a button of the pointer to the window.
    pub(crate) fn input(&mut self, input: MapInput) {
        if let Some(window) = &mut self.window {
            window.input(input);
        }
    }

    pub(crate) fn view(&self) -> Option<MapView> {
        self.window.as_ref().map(GalaxyWindow::view)
    }

    /// What a gamepad can choose now.
    pub(crate) fn targets(&self) -> Vec<MapTarget> {
        self.window
            .as_ref()
            .map(GalaxyWindow::targets)
            .unwrap_or_default()
    }

    /// Presses a target as the mouse would.
    pub(crate) fn activate(&mut self, id: &MapTargetId) {
        if let Some(window) = &mut self.window {
            window.activate(id);
        }
    }

    /// Zooms the galaxy about its middle.
    pub(crate) fn zoom(&mut self, notches: f32) {
        if let Some(window) = &mut self.window {
            window.zoom(notches);
        }
    }

    fn resize(&mut self, size: UVec2) {
        if self.size != size && size.min_element() > 0 {
            self.size = size;
            self.undrawn = true;
            if let Some(window) = &mut self.window {
                window.resize(size.as_vec2());
            }
        }
    }
}

/// How many frames to run now, and the part of a frame that is left over.
fn frames_due(behind: f64, seconds: f64) -> (u32, f64) {
    let due = behind + seconds.max(0.0) * FRAMES_A_SECOND;
    if due >= f64::from(MOST_FRAMES + 1) {
        return (MOST_FRAMES, 0.0);
    }
    (due as u32, due.fract())
}

/// Says whether the window can be opened. The first call starts to load it.
pub(super) fn kit(world: &mut World) -> Kit {
    let install = world
        .get_resource::<viewer::SharedInstall>()
        .map(|i| i.0.clone());
    let mut map = world.resource_mut::<MapWindow>();
    let map = &mut *map;
    if map.parts.is_some() {
        return Kit::Ready;
    }
    if map.missing {
        return Kit::Missing;
    }
    if map.reading.is_none() {
        let Some(install) = install else {
            return Kit::Reading;
        };
        map.reading = Some(AsyncComputeTaskPool::get().spawn(async move { Parts::read(install) }));
    }
    let Some(read) = map
        .reading
        .as_mut()
        .and_then(|task| block_on(poll_once(task)))
    else {
        return Kit::Reading;
    };
    map.reading = None;
    match read {
        Ok(parts) => {
            let library = parts.library.clone();
            map.parts = Some(parts);
            // The drawing code gets ready as soon as it has the movies, so the
            // first opening does not wait for that.
            world.resource_mut::<MapSurface>().library = Some(library);
            Kit::Ready
        }
        Err(why) => {
            warn!("galaxy map: {why}");
            map.missing = true;
            Kit::Missing
        }
    }
}

/// Takes over the parts as soon as they are read, also while the map is shut.
fn finish_loading(world: &mut World) {
    kit(world);
}

/// Loads the map once the player has been in an area for a moment, so the
/// first opening does not have to wait for it.
fn load_when_idle(
    mut commands: Commands,
    mut waited: Local<f32>,
    time: Res<Time<Real>>,
    area: Option<Res<viewer::AreaPlay>>,
    loading: Query<(), With<crate::LoadingScreen>>,
) {
    if area.is_none() || !loading.is_empty() || crate::charselect::active() {
        *waited = 0.0;
        return;
    }
    *waited += time.delta_secs().min(0.25);
    if *waited < IDLE {
        return;
    }
    *waited = 0.0;
    commands.queue(|world: &mut World| {
        let begun = galaxy_map_ui::warm_up(world);
        kit(world);
        world.resource_mut::<MapWindow>().warm = begun;
    });
}

/// Opens the window, at a place if one is named.
pub(super) fn open(world: &mut World, data: Arc<MapData>, at: Option<u64>) {
    let screen = world
        .query_filtered::<&Window, With<PrimaryWindow>>()
        .single(world)
        .map(physical_size)
        .unwrap_or_default();
    let mut map = world.resource_mut::<MapWindow>();
    let map = &mut *map;
    let Some(parts) = &map.parts else { return };
    map.window = Some(parts.window(seed()));
    (map.size, map.behind, map.undrawn) = (UVec2::ZERO, 0.0, true);
    map.resize(screen);
    if let Some(window) = &mut map.window {
        window.set_data(data.clone());
        if let Some(area) = at {
            window.open_at(area);
        }
    }
    map.data = Some(data);
}

/// A start for the window's small random choices that differs from one opening
/// to the next.
fn seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |now| now.as_nanos() as u64)
}

/// Gives the open window new contents, if they are new to it.
pub(super) fn set_data(world: &mut World, data: Arc<MapData>) {
    // The comparison comes first, so nothing counts as changed without need.
    let shown = &world.resource::<MapWindow>().data;
    if shown
        .as_ref()
        .is_some_and(|shown| Arc::ptr_eq(shown, &data) || **shown == *data)
    {
        return;
    }
    let mut map = world.resource_mut::<MapWindow>();
    if let Some(window) = &mut map.window {
        window.set_data(data.clone());
    }
    map.data = Some(data);
}

/// Moves the open window to a place.
pub(super) fn open_at(world: &mut World, area: u64) {
    if let Some(window) = &mut world.resource_mut::<MapWindow>().window {
        window.open_at(area);
    }
}

/// Goes back one view. The window asks the host to close it from its first
/// view.
pub(super) fn cancel(world: &mut World) {
    if let Some(window) = &mut world.resource_mut::<MapWindow>().window {
        window.cancel();
    }
}

/// Closes the window and forgets it.
pub(super) fn close(world: &mut World) {
    if let Some(mut map) = world.get_resource_mut::<MapWindow>() {
        (map.window, map.data) = (None, None);
    }
    if let Some(mut surface) = world.get_resource_mut::<MapSurface>() {
        surface.shown = false;
        surface.list = Arc::new(DrawList::default());
    }
}

fn physical_size(window: &Window) -> UVec2 {
    UVec2::new(window.physical_width(), window.physical_height())
}

/// Runs the open window, tells the host what the player did, and hands over
/// the new picture.
fn run(
    mut map: ResMut<MapWindow>,
    mut surface: ResMut<MapSurface>,
    time: Res<Time<Real>>,
    screens: Query<&Window, With<PrimaryWindow>>,
    overlay: Option<Res<Overlay>>,
    game: Option<Res<crate::Game>>,
) {
    if !map.is_open() {
        return;
    }
    let map = &mut *map;
    if let Ok(screen) = screens.single() {
        map.resize(physical_size(screen));
    }
    let (frames, rest) = frames_due(map.behind, time.delta_secs_f64());
    map.behind = rest;
    let Some(window) = &mut map.window else {
        return;
    };
    for _ in 0..frames {
        window.tick(1000.0 / FRAMES_A_SECOND);
    }
    for action in window.take_actions() {
        galaxy_map_ui::take_action(action);
    }
    // The map is a part of the HUD, and a hidden HUD hides it too.
    let shown =
        overlay.is_some_and(|o| o.shown) && !game.is_some_and(|game| game.hud_out_of_sight());
    if (frames > 0 || map.undrawn) && map.size.min_element() > 0 {
        map.undrawn = false;
        let list = window.draw();
        if surface.list.revision != list.revision || surface.size != map.size || !surface.shown {
            surface.list = Arc::new(list);
            surface.size = map.size;
        }
    }
    let shown = shown && !map.undrawn;
    if surface.shown != shown {
        surface.shown = shown;
    }
}

/// A window on the real movies, for tests that drive it without the game.
#[cfg(test)]
pub(super) fn window_for_tests(
    install: Arc<tor_vfs::Install>,
    size: Vec2,
) -> Result<GalaxyWindow, String> {
    window_and_movies_for_tests(install, size).map(|(window, _)| window)
}

/// The same with the movies, which a test needs to draw the window.
#[cfg(test)]
pub(super) fn window_and_movies_for_tests(
    install: Arc<tor_vfs::Install>,
    size: Vec2,
) -> Result<(GalaxyWindow, Arc<Library>), String> {
    let parts = Parts::read(install)?;
    let mut window = parts.window(7);
    window.resize(size);
    Ok((window, parts.library))
}

/// Runs a window for some seconds.
#[cfg(test)]
pub(super) fn run_for_tests(window: &mut GalaxyWindow, seconds: f64) {
    for _ in 0..(seconds * FRAMES_A_SECOND).ceil() as u32 {
        window.tick(1000.0 / FRAMES_A_SECOND);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_keeps_its_own_frame_rate() {
        // 144 frames a second on the screen for one second.
        let (mut behind, mut frames) = (0.0, 0);
        for _ in 0..144 {
            let (now, rest) = frames_due(behind, 1.0 / 144.0);
            (behind, frames) = (rest, frames + now);
        }
        assert!((29..=30).contains(&frames), "{frames}");
        assert_eq!(frames_due(0.0, 0.0), (0, 0.0));
    }

    #[test]
    fn a_long_pause_is_not_caught_up_on() {
        assert_eq!(frames_due(0.5, 10.0), (MOST_FRAMES, 0.0));
        let (frames, rest) = frames_due(0.0, 0.1);
        assert_eq!(frames, 3);
        assert!(rest < 1e-9 || rest > 1.0 - 1e-9);
    }

    #[test]
    fn the_picture_of_a_place_has_its_own_size() {
        let symbol = "img://gfx/symbols/gm_player.dds";
        assert_eq!(address(symbol), symbol);
        let tython = "img://gfx/galaxymap/tython.dds";
        assert_eq!(address(tython), format!("{tython}:1024,1024"));
    }
}
