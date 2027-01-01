//! The galaxy map's window and its first view, the whole galaxy.

use std::sync::Arc;

use bevy::math::{Rect, Vec2};

use super::movie::Library;
use super::planet::{PlanetPart, PlanetView};
use super::stage::{ClipId, Frame};
use super::strings::{Line, MapStrings};
use super::text::Fonts;
use super::types::{DrawList, MapAction, MapData, MapInput, PlaceInfo, RegionInfo};
use super::widgets::places::{Known, PlaceButton, event_number, mark, tooltip, zone_marks};
use super::widgets::{
    Button, ClikButton, ClikEvent, PictureSource, Pointer, PointerEvent, Scene, TipPlace, covers,
    virtual_stage,
};

mod motion;
#[cfg(test)]
mod tests;

use motion::{Motion, WHOLE};

const SOUND_REGION: &str = "Play_gui_galaxy_map_select_region";
const SOUND_PLACE: &str = "Play_gui_galaxy_map_select_world";
const SOUND_LEAVE_PLACE: &str = "Play_gui_galaxy_map_exit_worldmap";

/// The regions that the movie draws.
const REGION_CLIPS: [&str; 6] = [
    "mc_regionWildSpace",
    "mc_regionUnknownRegions",
    "mc_regionSeatOfTheEmpire",
    "mc_regionHuttSpace",
    "mc_regionDistantOuterRim",
    "mc_regionCorewardWorlds",
];
/// How many buttons for places the movie has, from `mc_btnLoc0` on.
const PLACE_CLIPS: usize = 80;

/// The distance of the buttons from the lower edge of the window.
const EXIT_HEIGHT: f32 = 50.0;
const WORLD_MAP_HEIGHT: f32 = 175.0;
const WORLD_MAP_LEFT: f32 = -25.0;
const SHIP_LEFT: f32 = 105.0;
/// The depth of the ship's icon in its button.
const SHIP_ICON_DEPTH: u16 = 1;

/// The length of one pulse of the red light in a fight, in milliseconds.
const PULSE: f64 = 1_500.0;

/// What the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MapView {
    Galaxy {
        zoomed: bool,
        moving: bool,
    },
    /// The close view of a place, by their ids.
    Place {
        area: u64,
        zone: Option<u64>,
    },
}

/// Something in the window that can be pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum MapTargetId {
    Region(i64),
    Place(u64),
    /// A landing zone in the close view.
    Zone(u64),
    Travel,
    Exit,
    /// The button back to the galaxy.
    Back,
    WorldMap,
    Ship,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MapTargetKind {
    Region,
    Place,
    Zone,
    Button,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MapTarget {
    pub(crate) id: MapTargetId,
    /// The name or the words that describe it. It is empty for the ship's
    /// button, which has none.
    pub(crate) label: String,
    /// In physical pixels of the window.
    pub(crate) rect: Rect,
    pub(crate) disabled: bool,
    pub(crate) kind: MapTargetKind,
}

/// A part of the window that takes the pointer. Regions and places go by their
/// position in their lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Region(usize),
    Place(usize),
    Exit,
    Back,
    WorldMap,
    Ship,
    Planet(PlanetPart),
}

#[derive(Debug)]
struct Region {
    clip_name: &'static str,
    button: Button,
    /// `None` when the game's table does not have the region. It is hidden
    /// then.
    info: Option<RegionInfo>,
}

/// The button of a place on the galaxy.
#[derive(Debug)]
struct Place {
    look: PlaceButton,
    marks: u32,
    /// Whether the icon is grown. Ordinary places are dots on the whole map.
    grown: bool,
    /// The map's scale that the button knows, as a factor. It is 0 before the
    /// first one.
    scale: f32,
    /// Whether the pointer goes through the button.
    dot: bool,
}

/// Whether a place always shows its whole icon and its name.
fn always_shown(marks: u32, has_group: bool) -> bool {
    has_group || marks & (mark::MISSION | mark::FLEET | mark::EVENT_GALACTIC) != 0
}

impl Place {
    fn new(scene: &mut Scene, clip: ClipId, info: &PlaceInfo) -> Self {
        let mut look = PlaceButton::new(scene, clip, &info.name, info.at, info.callout);
        look.button.sounds.press = Some(SOUND_PLACE);
        Self {
            look,
            marks: 0,
            grown: true,
            scale: 0.0,
            dot: false,
        }
    }

    /// Fits the button to the map's scale. Its size on the screen stays the
    /// same.
    fn set_scale(&mut self, scene: &mut Scene, scale: f32, alpha: f32, force: bool) {
        self.scale = scale;
        if scale == 0.0 {
            return;
        }
        let clip = self.look.button.clip;
        scene.stage.set_scale(clip, Vec2::splat(100.0 / scale));
        let zoomed = scale > 1.1;
        let always = always_shown(self.marks, self.look.has_group);
        if !always && (zoomed != self.grown || force) {
            let way = if zoomed { "smallToBig" } else { "bigToSmall" };
            scene.play_from(clip, "m_buttonBG", Frame::Label(way));
        }
        self.grown = zoomed;
        self.dot = !always && !zoomed;
        scene.stage.set_hit_test_disabled(clip, self.dot);
        if let Some(callout) = self.look.callout {
            scene
                .stage
                .set_alpha(callout, if always { 100.0 } else { alpha });
        }
    }

    /// Shows the icon for what is known of the place. Nothing happens when it
    /// has the same things as before.
    fn update_icon(&mut self, scene: &mut Scene, info: &PlaceInfo, known: Known) {
        let marks = info.zones.iter().map(|zone| zone_marks(zone, known)).max();
        let marks = marks.unwrap_or(0);
        if marks == self.marks {
            return;
        }
        self.marks = marks;
        // The game takes the number from the landing zone that it looks at
        // last, which is the first one of the list.
        let event = info.zones.first().map_or(0, |z| event_number(z, known));
        self.look.set_icon(scene, marks, event);
        // The label of an ordinary place stays away until the map moves again.
        self.set_scale(scene, self.scale, 0.0, true);
    }

    fn update_group(&mut self, scene: &mut Scene, info: &PlaceInfo, player: &str) {
        let group = info.zones.iter().rev().flat_map(|zone| &zone.group);
        self.look.set_group(scene, player, group);
        self.set_scale(scene, self.scale, 0.0, true);
    }
}

/// The clips of the window that its code moves or changes.
struct Clips {
    window: ClipId,
    background: Option<ClipId>,
    /// The map and the holders around it.
    galaxy: ClipId,
    map: ClipId,
    planet: ClipId,
    places: Option<ClipId>,
    transition: Option<ClipId>,
    wheel: Option<ClipId>,
    overlay: Option<ClipId>,
    flash: Option<ClipId>,
}

/// The galaxy map's window. It is made when the map opens.
pub(crate) struct GalaxyWindow {
    scene: Scene,
    strings: MapStrings,
    data: Arc<MapData>,
    clips: Clips,
    motion: Motion,
    pointer: Pointer<Part>,
    /// The pointer is over something else than the map.
    pointer_away: bool,
    regions: Vec<Region>,
    /// Whether the regions took the pointer at the last look.
    regions_listen: bool,
    places: Vec<Place>,
    /// Buttons for places beyond those that the movie has.
    more_places: Vec<ClipId>,
    exit: Option<ClikButton>,
    back: Option<ClikButton>,
    world_map: Option<Button>,
    ship: Option<Button>,
    /// Whether the close view is on. It can be on without [`Self::planet`]
    /// when a movie is missing.
    close: bool,
    planet: Option<PlanetView>,
    /// How far the red light is in its pulse, in milliseconds.
    pulse: Option<f64>,
}

impl GalaxyWindow {
    pub(crate) fn new(
        library: Arc<Library>,
        fonts: Arc<Fonts>,
        strings: MapStrings,
        pictures: PictureSource,
        seed: u64,
    ) -> Self {
        let mut scene = Scene::new(library, fonts, pictures, seed);
        scene.set_tooltip_shadow(strings.colours.tooltip_shadow);
        let root = scene.stage.root();
        let movie = match scene.library.root("bwaui_galaxymap") {
            Some(symbol) => scene.stage.attach(root, &symbol, "galaxymap"),
            None => scene.stage.attach_empty(root, "galaxymap"),
        };
        let window = scene.find(movie, "GalaxyMapWindow").unwrap_or(movie);
        let galaxy = scene.find(window, "mc_galaxymap").unwrap_or(window);
        let map = scene.find(galaxy, "mc_mapMC").unwrap_or(galaxy);
        let clips = Clips {
            window,
            background: scene.find(window, "mc_bgMC"),
            galaxy,
            map,
            planet: scene
                .find(galaxy, "mc_locationDisplayContainer")
                .unwrap_or(galaxy),
            places: scene.find(map, "mc_iconsContainerMC"),
            transition: scene.find(galaxy, "mc_animPOIDisplayTransitionMC"),
            wheel: scene.find(window, "mc_mouseWheelMC"),
            overlay: scene.find(window, "mc_overlayFX"),
            flash: scene.find(window, "mc_combatFlashMC"),
        };
        for clip in [clips.overlay, clips.flash].into_iter().flatten() {
            scene.stage.set_hit_test_disabled(clip, true);
        }
        if let Some(flash) = clips.flash {
            scene.stage.set_alpha(flash, 0.0);
        }

        let label = strings.get(Line::ExitMap);
        let exit = scene
            .find(window, "btnExit")
            .map(|clip| ClikButton::with_label(&mut scene, clip, label));
        let label = strings.get(Line::GalaxyView);
        let back = scene
            .find(window, "btnBack")
            .map(|clip| ClikButton::with_label(&mut scene, clip, label));
        let world_map = scene.find(window, "mc_btnWorldMap").map(|clip| {
            let mut button = Button::new(&mut scene, clip);
            button.docked = false;
            button.tooltip = strings.get(Line::OpenWorldMap).to_string();
            button
        });
        let ship = scene.find(window, "mc_btnPlayerShip").map(|clip| {
            let mut button = Button::new(&mut scene, clip);
            button.docked = false;
            button
        });
        let mut regions = Vec::new();
        for clip_name in REGION_CLIPS {
            let path = format!("mc_regionsMC.{clip_name}");
            let Some(clip) = scene.find(map, &path) else {
                continue;
            };
            scene.stage.set_visible(clip, false);
            let mut button = Button::new(&mut scene, clip);
            button.sounds.press = None;
            button.sounds.release = Some(SOUND_REGION);
            regions.push(Region {
                clip_name,
                button,
                info: None,
            });
        }

        let mut window = Self {
            scene,
            strings,
            data: Arc::default(),
            clips,
            motion: Motion::default(),
            pointer: Pointer::default(),
            pointer_away: true,
            regions,
            regions_listen: true,
            places: Vec::new(),
            more_places: Vec::new(),
            exit,
            back,
            world_map,
            ship,
            close: false,
            planet: None,
            pulse: None,
        };
        window.hide_unused_places();
        window.show_ship_offer();
        window.show_ship_icon();
        window.show_galaxy();
        window.resize(window.scene.size);
        window
    }

    /// Fits the window to a size in physical pixels. The map returns to 100%.
    pub(crate) fn resize(&mut self, size: Vec2) {
        if size.min_element() <= 0.0 {
            return;
        }
        self.scene.size = size;
        self.scene.stage.set_view(size);
        // This comes before the new centre, as in SWTOR. A map that was zoomed
        // goes back to its old centre.
        self.motion.reset();
        self.apply_region_input();

        let (scale, stage) = virtual_stage(size);
        let scene = &mut self.scene;
        let clips = &self.clips;
        scene
            .stage
            .set_scale(clips.window, Vec2::splat(scale * 100.0));
        self.motion.centre = (stage - map_size(scene, clips.map)) * 0.5;
        self.motion.at = self.motion.centre;
        scene.stage.set_position(clips.map, self.motion.at);
        for (clip, size) in [
            (clips.background, stage),
            (clips.overlay, stage),
            (clips.transition, stage * 1.1),
            (clips.flash, stage + 6.0),
        ] {
            if let Some(clip) = clip {
                scene.stage.set_size(clip, size);
            }
        }
        if let Some(exit) = &self.exit {
            let x = stage.x - scene.stage.size(exit.clip).x * 0.5;
            let at = Vec2::new(x, stage.y - EXIT_HEIGHT);
            scene.stage.set_position(exit.clip, at);
        }
        let y = (stage.y - WORLD_MAP_HEIGHT).floor();
        for (button, x) in [(&self.world_map, WORLD_MAP_LEFT), (&self.ship, SHIP_LEFT)] {
            if let Some(button) = button {
                scene.stage.set_position(button.clip, Vec2::new(x, y));
            }
        }
        if let Some(planet) = &mut self.planet {
            planet.resize(scene);
        }
        self.scene.place_tooltip();
    }

    /// Shows new contents. While the map has the same places as before, only
    /// their icons change.
    pub(crate) fn set_data(&mut self, data: Arc<MapData>) {
        let old = std::mem::replace(&mut self.data, data);
        if old.regions != self.data.regions || !same_places(&old.places, &self.data.places) {
            self.build_places();
        } else {
            self.refresh_places(&old);
        }
        if old.ship_upsell != self.data.ship_upsell {
            self.show_ship_offer();
        }
        if old.ship != self.data.ship {
            self.show_ship_icon();
        }
        self.set_combat(self.data.in_combat);
    }

    /// Opens the close view of a place, or of the place that has a landing
    /// zone with this id.
    pub(crate) fn open_at(&mut self, area: u64) {
        match self.place_with(area) {
            Some(place) => self.show_place(place, Some(area)),
            None => bevy::log::warn!("galaxy map: no place has the id {area}"),
        }
    }

    /// The place with this id, or else the one that has a landing zone with it.
    /// The game looks through the landing zones from the last place to the
    /// first.
    fn place_with(&self, area: u64) -> Option<usize> {
        let places = &self.data.places;
        let own = places.iter().position(|place| place.area == area);
        own.or_else(|| {
            places
                .iter()
                .rposition(|place| place.zones.iter().any(|zone| zone.area == area))
        })
    }

    /// Shows a place as if the pointer were over it, for a mission that the
    /// pointer is over in the mission tracker. `area` is the id of the place
    /// or of one of its landing zones. `None` takes the pointer off every
    /// place, which also hides the tooltip.
    ///
    /// The look stays until the next `None`, or until the real pointer comes
    /// to the place and leaves it.
    pub(crate) fn highlight(&mut self, area: Option<u64>) {
        let Some(area) = area else {
            for place in &mut self.places {
                place
                    .look
                    .button
                    .pointer(&mut self.scene, PointerEvent::RollOut);
            }
            return;
        };
        if self.close {
            return;
        }
        let index = self.place_with(area);
        if let Some(place) = index.and_then(|index| self.places.get_mut(index)) {
            place.look.button.highlight(&mut self.scene);
        }
    }

    pub(crate) fn input(&mut self, input: MapInput) {
        match input {
            MapInput::Move(at) => {
                self.set_mouse(at);
                let events = self.pointer.moved(self.part_at_mouse());
                self.dispatch(events);
                if !self.close {
                    let mouse = self.virtual_mouse();
                    self.motion.mouse_moved(mouse);
                    self.apply_region_input();
                }
                if let Some(planet) = &mut self.planet {
                    planet.mouse_moved(&mut self.scene, &self.strings);
                }
                self.scene.place_tooltip();
            }
            MapInput::Press(at) => {
                self.set_mouse(at);
                if !self.close {
                    self.motion.mouse_down();
                }
                let events = self.pointer.press(self.part_at_mouse());
                self.dispatch(events);
            }
            MapInput::Release(at) => {
                self.set_mouse(at);
                self.motion.mouse_up();
                if let Some(planet) = &mut self.planet {
                    planet.mouse_released();
                }
                let events = self.pointer.release(self.part_at_mouse());
                self.dispatch(events);
            }
            MapInput::Wheel(at, notches) => {
                self.set_mouse(at);
                if let Some(planet) = &mut self.planet {
                    planet.wheel(&mut self.scene, &self.strings, at, notches);
                }
                // The map zooms behind the close view too, as in SWTOR.
                if self.wheel_reaches_map() {
                    let mouse = self.virtual_mouse();
                    self.motion.wheel(notches, mouse);
                    self.apply_region_input();
                }
            }
            MapInput::Leave => {
                self.pointer_away = true;
                let events = self.pointer.moved(None);
                self.dispatch(events);
            }
        }
    }

    /// Goes back from the close view to the galaxy, or closes the map.
    pub(crate) fn cancel(&mut self) {
        if self.close {
            self.scene.sound(SOUND_LEAVE_PLACE);
            self.show_galaxy();
        } else {
            self.scene.actions.push(MapAction::Close);
        }
    }

    /// Runs one frame of the movies. `ms` is its length.
    pub(crate) fn tick(&mut self, ms: f64) {
        self.scene.stage.tick();
        if self.motion.moving {
            let (_, stage) = virtual_stage(self.scene.size);
            let map = map_size(&self.scene, self.clips.map);
            self.motion.tick(stage, map);
            self.apply_motion();
            self.apply_region_input();
        }
        self.pulse_flash(ms);
        for button in [&mut self.exit, &mut self.back].into_iter().flatten() {
            button.tick(&mut self.scene, ms);
        }
        if let Some(planet) = &mut self.planet {
            planet.tick(&mut self.scene, &self.strings, ms);
        }
        // Clips can move away from under a pointer that stands still.
        let events = self.pointer.moved(self.part_at_mouse());
        self.dispatch(events);
        self.scene.place_tooltip();
    }

    pub(crate) fn take_actions(&mut self) -> Vec<MapAction> {
        std::mem::take(&mut self.scene.actions)
    }

    pub(crate) fn draw(&mut self) -> DrawList {
        let fonts = self.scene.fonts.clone();
        self.scene.stage.draw(&fonts)
    }

    pub(crate) fn view(&self) -> MapView {
        match &self.planet {
            Some(planet) => MapView::Place {
                area: planet.info().area,
                zone: planet.selected_area(),
            },
            None => MapView::Galaxy {
                zoomed: self.motion.target_scale > WHOLE,
                moving: self.motion.moving,
            },
        }
    }

    /// Everything that can be pressed now and is on the screen.
    pub(crate) fn targets(&self) -> Vec<MapTarget> {
        use MapTargetKind as Kind;

        let mut out = Vec::new();
        let screen = Rect {
            min: Vec2::ZERO,
            max: self.scene.size,
        };
        let stage = &self.scene.stage;
        let mut add = |id, kind, label: &str, clip: Option<ClipId>, disabled| {
            let rect = clip.and_then(|clip| stage.bounds(clip, stage.root()));
            if let Some(rect) = rect.filter(|rect| screen.contains(rect.center())) {
                out.push(MapTarget {
                    id,
                    label: label.to_string(),
                    rect,
                    disabled,
                    kind,
                });
            }
        };

        if let Some(planet) = &self.planet {
            for (_, zone, clip) in planet.open_zones() {
                let id = MapTargetId::Zone(zone.area);
                add(id, Kind::Zone, &zone.name, Some(clip), false);
            }
            if let Some((clip, disabled)) = planet.travel_button() {
                let label = self.strings.get(Line::TravelNow);
                add(
                    MapTargetId::Travel,
                    Kind::Button,
                    label,
                    Some(clip),
                    disabled,
                );
            }
        }
        if !self.close {
            if self.motion.regions_on {
                for region in &self.regions {
                    if let Some(info) = &region.info {
                        let button = &region.button;
                        let id = MapTargetId::Region(info.id);
                        add(
                            id,
                            Kind::Region,
                            &info.name,
                            button.hotspot,
                            button.disabled,
                        );
                    }
                }
            }
            for (place, info) in self.places.iter().zip(&self.data.places) {
                if !place.dot {
                    let id = MapTargetId::Place(info.area);
                    add(
                        id,
                        Kind::Place,
                        &info.name,
                        place.look.button.hotspot,
                        false,
                    );
                }
            }
        }
        if self.close {
            let clip = self.back.as_ref().map(|button| button.clip);
            let label = self.strings.get(Line::GalaxyView);
            add(MapTargetId::Back, Kind::Button, label, clip, false);
        }
        let clip = self.exit.as_ref().map(|button| button.clip);
        let label = self.strings.get(Line::ExitMap);
        add(MapTargetId::Exit, Kind::Button, label, clip, false);
        let clip = self.world_map.as_ref().and_then(|button| button.hotspot);
        let label = self.strings.get(Line::OpenWorldMap);
        add(MapTargetId::WorldMap, Kind::Button, label, clip, false);
        let clip = self.ship.as_ref().and_then(|button| button.hotspot);
        add(MapTargetId::Ship, Kind::Button, "", clip, false);
        out
    }

    /// Presses a target as the mouse would. A target that takes no mouse now
    /// does nothing.
    pub(crate) fn activate(&mut self, id: &MapTargetId) {
        let Some(part) = self.part_of(id) else {
            return;
        };
        let events: &[PointerEvent] = if matches!(part, Part::Place(_)) {
            // The press already opens the close view, and the button is gone
            // by the release.
            &[PointerEvent::Press, PointerEvent::ReleaseOutside]
        } else {
            &[
                PointerEvent::Press,
                PointerEvent::Release,
                PointerEvent::RollOut,
            ]
        };
        self.dispatch(events.iter().map(|event| (part, *event)).collect());
    }

    /// Zooms the galaxy about the middle of the window.
    pub(crate) fn zoom(&mut self, notches: f32) {
        if self.close {
            return;
        }
        let (_, stage) = virtual_stage(self.scene.size);
        let middle = stage * 0.5 - self.scene.stage.position(self.clips.galaxy);
        self.motion.wheel(notches, middle);
        self.apply_region_input();
    }

    fn part_of(&self, id: &MapTargetId) -> Option<Part> {
        match *id {
            MapTargetId::Region(id) => {
                let on = !self.close && self.motion.regions_on;
                let is_it = |r: &Region| r.info.as_ref().is_some_and(|info| info.id == id);
                let region = self.regions.iter().position(is_it).filter(|_| on);
                region.map(Part::Region)
            }
            MapTargetId::Place(area) => {
                let place = self.data.places.iter().position(|p| p.area == area)?;
                let on = !self.close && !self.places.get(place)?.dot;
                on.then_some(Part::Place(place))
            }
            MapTargetId::Zone(area) => {
                let mut zones = self.planet.as_ref()?.open_zones();
                let (zone, ..) = zones.find(|(_, zone, _)| zone.area == area)?;
                Some(Part::Planet(PlanetPart::Zone(zone)))
            }
            MapTargetId::Travel => {
                self.planet.as_ref()?;
                Some(Part::Planet(PlanetPart::Travel))
            }
            MapTargetId::Exit => Some(Part::Exit),
            MapTargetId::Back => self.close.then_some(Part::Back),
            MapTargetId::WorldMap => Some(Part::WorldMap),
            MapTargetId::Ship => Some(Part::Ship),
        }
    }

    fn set_mouse(&mut self, at: Vec2) {
        self.scene.mouse = at;
        self.pointer_away = false;
    }

    /// The pointer's place for zooms and drags, on the virtual stage.
    ///
    /// Open question: does SWTOR scale the pointer too? Its code reads the raw
    /// place on the screen, which is the same only at 1920 by 1080. Nobody has
    /// checked how it behaves on larger screens. This function is the one
    /// place to change then.
    ///
    /// The game does not take away the place of the map's holder, so a zoom
    /// drifts a little.
    fn virtual_mouse(&self) -> Vec2 {
        self.scene.mouse / virtual_stage(self.scene.size).0
    }

    /// Every clip that takes the pointer now.
    fn pointer_clips(&self) -> Vec<(ClipId, Part)> {
        let mut out = Vec::new();
        if !self.close {
            if self.motion.regions_on {
                for (i, region) in self.regions.iter().enumerate() {
                    if region.info.is_some() {
                        out.extend(region.button.hotspot.map(|clip| (clip, Part::Region(i))));
                    }
                }
            }
            for (i, place) in self.places.iter().enumerate() {
                if !place.dot {
                    out.extend(place.look.button.hotspot.map(|clip| (clip, Part::Place(i))));
                }
            }
        }
        if let Some(planet) = &self.planet {
            let parts = planet.targets().into_iter();
            out.extend(parts.map(|(clip, part)| (clip, Part::Planet(part))));
        }
        out.extend(self.exit.as_ref().map(|button| (button.clip, Part::Exit)));
        if self.close {
            out.extend(self.back.as_ref().map(|button| (button.clip, Part::Back)));
        }
        for (button, part) in [(&self.world_map, Part::WorldMap), (&self.ship, Part::Ship)] {
            let clip = button.as_ref().and_then(|button| button.hotspot);
            out.extend(clip.map(|clip| (clip, part)));
        }
        out
    }

    fn part_at_mouse(&self) -> Option<Part> {
        if self.pointer_away {
            return None;
        }
        let parts = self.pointer_clips();
        let clips: Vec<_> = parts.iter().map(|(clip, _)| *clip).collect();
        let hit = self.scene.stage.hit(self.scene.mouse, &clips)?;
        parts
            .into_iter()
            .find(|(clip, _)| *clip == hit)
            .map(|(_, part)| part)
    }

    /// The wheel zooms only where no button of the window is above the map.
    fn wheel_reaches_map(&self) -> bool {
        let inside = self
            .clips
            .wheel
            .is_some_and(|clip| covers(&self.scene, clip, self.scene.mouse));
        inside
            && !matches!(
                self.part_at_mouse(),
                Some(Part::Exit | Part::Back | Part::WorldMap | Part::Ship)
            )
    }

    fn dispatch(&mut self, events: Vec<(Part, PointerEvent)>) {
        for (part, event) in events {
            self.handle(part, event);
        }
    }

    fn handle(&mut self, part: Part, event: PointerEvent) {
        let scene = &mut self.scene;
        let released = event == PointerEvent::Release;
        match part {
            Part::Region(i) => {
                let Some(region) = self.regions.get_mut(i) else {
                    return;
                };
                if region.button.pointer(scene, event)
                    && released
                    && let Some(info) = &region.info
                {
                    self.motion.go_to(info.zoom_to, info.zoom_percent);
                    self.apply_region_input();
                }
            }
            Part::Place(i) => self.handle_place(i, event),
            Part::Exit => {
                let button = self.exit.as_mut();
                if button.and_then(|b| b.pointer(scene, event)) == Some(ClikEvent::Click) {
                    scene.actions.push(MapAction::Close);
                }
            }
            Part::Back => {
                let button = self.back.as_mut();
                if button.and_then(|b| b.pointer(scene, event)) == Some(ClikEvent::Click)
                    && self.close
                {
                    self.show_galaxy();
                }
            }
            Part::WorldMap | Part::Ship => {
                let (button, action) = if part == Part::Ship {
                    (&mut self.ship, MapAction::Ship)
                } else {
                    (&mut self.world_map, MapAction::WorldMap)
                };
                if button.as_mut().is_some_and(|b| b.pointer(scene, event)) && released {
                    scene.actions.push(action);
                }
            }
            Part::Planet(part) => {
                if let Some(planet) = &mut self.planet {
                    planet.pointer(scene, &self.strings, part, event);
                }
            }
        }
    }

    fn handle_place(&mut self, index: usize, event: PointerEvent) {
        let scene = &mut self.scene;
        let Some(place) = self.places.get_mut(index) else {
            return;
        };
        if !place.look.button.pointer(scene, event) {
            return;
        }
        match event {
            PointerEvent::RollOver => {
                let data = self.data.clone();
                let Some(info) = data.places.get(index) else {
                    return;
                };
                let zones = || info.zones.iter().rev();
                let group = zones().flat_map(|zone| &zone.group);
                let missions = zones().flat_map(|zone| &zone.missions);
                let text = tooltip(&self.strings, &data.player, group, missions);
                scene.show_tooltip(&text, TipPlace::Mouse);
            }
            PointerEvent::Press => self.show_place(index, None),
            PointerEvent::Release => {}
            // A pointer that comes back with the button down shows no tooltip.
            PointerEvent::RollOut
            | PointerEvent::DragOut
            | PointerEvent::DragOver
            | PointerEvent::ReleaseOutside => scene.hide_tooltip(),
        }
    }

    /// Tells the regions whether they take the pointer. They lose it while the
    /// map is zoomed.
    fn apply_region_input(&mut self) {
        let on = self.motion.regions_on;
        if std::mem::replace(&mut self.regions_listen, on) == on || on {
            return;
        }
        self.pointer.forget(|part| matches!(part, Part::Region(_)));
        for region in &mut self.regions {
            region.button.forget_pointer(&mut self.scene);
        }
    }

    fn apply_motion(&mut self) {
        let (scene, map) = (&mut self.scene, self.clips.map);
        scene.stage.set_scale(map, Vec2::splat(self.motion.scale));
        scene.stage.set_position(map, self.motion.at);
        self.scale_places();
    }

    fn scale_places(&mut self) {
        let (scale, alpha) = (self.motion.scale / 100.0, self.motion.label_alpha);
        for place in &mut self.places {
            place.set_scale(&mut self.scene, scale, alpha, false);
        }
    }

    fn play_transition(&mut self, label: &str) {
        if let Some(clip) = self.clips.transition {
            self.scene.stage.goto_and_play(clip, Frame::Label(label));
        }
    }

    fn show_back(&mut self, visible: bool) {
        if let Some(back) = &self.back {
            self.scene.stage.set_visible(back.clip, visible);
        }
    }

    fn close_planet(&mut self) {
        if let Some(planet) = self.planet.take() {
            planet.close(&mut self.scene);
        }
        self.pointer.forget(|part| matches!(part, Part::Planet(_)));
    }

    fn show_galaxy(&mut self) {
        self.close = false;
        self.scene.hide_tooltip();
        self.play_transition("OutAnimation");
        self.scene.stage.set_visible(self.clips.map, true);
        self.close_planet();
        self.show_back(false);
    }

    fn show_place(&mut self, place: usize, ask: Option<u64>) {
        self.close_planet();
        self.close = true;
        self.scene.hide_tooltip();
        self.scene.stage.set_visible(self.clips.map, false);
        self.play_transition("InAnimation");
        self.show_back(true);
        self.planet = PlanetView::open(
            &mut self.scene,
            &self.strings,
            self.clips.planet,
            self.data.clone(),
            place,
            ask,
        );
    }

    /// Makes the buttons of all places anew. A close view that is open stays
    /// open if its place is still there.
    fn build_places(&mut self) {
        let open = self.planet.as_ref().map(|planet| {
            let area = planet.info().area;
            (area, planet.selected_area())
        });
        self.close_planet();
        self.pointer
            .forget(|part| matches!(part, Part::Region(_) | Part::Place(_)));
        self.scene.hide_tooltip();
        for clip in self.more_places.drain(..) {
            self.scene.stage.remove(clip);
        }
        self.places.clear();

        let data = self.data.clone();
        for region in &mut self.regions {
            let mut infos = data.regions.iter();
            region.info = infos.rfind(|info| info.clip == region.clip_name).cloned();
            let scene = &mut self.scene;
            scene
                .stage
                .set_visible(region.button.clip, region.info.is_some());
            // A region without a place the player knows is off.
            let known = region
                .info
                .as_ref()
                .is_some_and(|info| data.places.iter().any(|place| place.region == info.id));
            region.button.set_disabled(scene, !known);
        }
        for (i, info) in data.places.iter().enumerate() {
            let Some(clip) = self.place_clip(i) else {
                break;
            };
            self.scene.stage.set_visible(clip, true);
            self.places.push(Place::new(&mut self.scene, clip, info));
        }
        for known in Known::STEPS {
            for (place, info) in self.places.iter_mut().zip(&data.places) {
                place.update_icon(&mut self.scene, info, known);
            }
        }
        for (place, info) in self.places.iter_mut().zip(&data.places) {
            place.update_group(&mut self.scene, info, &data.player);
        }
        self.hide_unused_places();
        self.scale_places();

        if let Some((area, zone)) = open {
            match data.places.iter().position(|place| place.area == area) {
                Some(place) => self.show_place(place, zone),
                None => self.show_galaxy(),
            }
        }
    }

    /// The clip for a place. The movie has a number of them, and the window
    /// makes more when they run out.
    fn place_clip(&mut self, index: usize) -> Option<ClipId> {
        let holder = self.clips.places?;
        if index < PLACE_CLIPS
            && let Some(clip) = self.scene.find(holder, &format!("mc_btnLoc{index}"))
        {
            return Some(clip);
        }
        let symbol = self
            .scene
            .symbol("bwaui_galaxymap_shared", "locationButton")?;
        let name = format!("locationButton{index}");
        let clip = self.scene.stage.attach(holder, &symbol, &name);
        self.more_places.push(clip);
        Some(clip)
    }

    fn hide_unused_places(&mut self) {
        let Some(holder) = self.clips.places else {
            return;
        };
        for i in self.places.len()..PLACE_CLIPS {
            self.scene.show(holder, &format!("mc_btnLoc{i}"), false);
        }
    }

    /// Takes new missions, events and group members for the same places.
    fn refresh_places(&mut self, old: &MapData) {
        let data = self.data.clone();
        // The time that an event has left does not change an icon.
        let shown = |data: &MapData| -> Vec<_> {
            let zones = data.places.iter().flat_map(|place| &place.zones);
            zones
                .map(|zone| {
                    let events = zone.events.iter().map(|event| (event.kind, event.icon));
                    (zone.missions.clone(), events.collect::<Vec<_>>())
                })
                .collect()
        };
        if shown(old) != shown(&data) {
            for known in [Known::Missions, Known::Events] {
                for (place, info) in self.places.iter_mut().zip(&data.places) {
                    place.update_icon(&mut self.scene, info, known);
                }
            }
        }
        for ((place, new), old) in self.places.iter_mut().zip(&data.places).zip(&old.places) {
            let groups = new.zones.iter().zip(&old.zones);
            if groups.into_iter().any(|(new, old)| new.group != old.group) {
                place.update_group(&mut self.scene, new, &data.player);
            }
        }
        if let Some(planet) = &mut self.planet {
            planet.set_data(&mut self.scene, data);
        }
    }

    /// Shows whether the ship's button offers to buy the perk.
    fn show_ship_offer(&mut self) {
        let Some(ship) = &mut self.ship else { return };
        let offer = self.data.ship_upsell;
        ship.tooltip = if offer {
            self.strings.get(Line::BuyShipPerk).to_string()
        } else {
            String::new()
        };
        self.scene.show(ship.clip, "mc_upsellMC", offer);
    }

    /// Shows the ship of the player's class. The movie gives the icon no name,
    /// but it is alone at its depth.
    fn show_ship_icon(&mut self) {
        let Some(ship) = &self.ship else { return };
        let class = self.data.ship;
        if class.is_empty() {
            return;
        }
        let stage = &mut self.scene.stage;
        if let Some(icon) = stage.child_at_depth(ship.clip, SHIP_ICON_DEPTH) {
            stage.goto_and_stop(icon, Frame::Label(class));
        }
    }

    /// Starts or stops the red light. It stops where it is, as in SWTOR.
    fn set_combat(&mut self, in_combat: bool) {
        self.pulse = in_combat.then(|| self.pulse.unwrap_or(0.0));
    }

    fn pulse_flash(&mut self, ms: f64) {
        let (Some(at), Some(flash)) = (&mut self.pulse, self.clips.flash) else {
            return;
        };
        *at = (*at + ms) % PULSE;
        self.scene.stage.set_alpha(flash, pulse_alpha(*at));
    }
}

/// How much the red light shows at a time of its pulse, in percent.
fn pulse_alpha(at: f64) -> f32 {
    let half = PULSE * 0.5;
    ((1.0 - (at / half - 1.0).abs()) * 100.0) as f32
}

/// The map's size at 100%.
fn map_size(scene: &Scene, map: ClipId) -> Vec2 {
    let scale = scene.stage.scale(map) / 100.0;
    scene.stage.size(map) / scale.max(Vec2::splat(0.01))
}

/// Whether two lists have the same places with the same landing zones, so
/// that their buttons can stay.
fn same_places(old: &[PlaceInfo], new: &[PlaceInfo]) -> bool {
    old.len() == new.len()
        && old.iter().zip(new).all(|(a, b)| {
            (a.area, a.region, a.at, a.callout) == (b.area, b.region, b.at, b.callout)
                && (&a.name, &a.movie, &a.image) == (&b.name, &b.movie, &b.image)
                && a.zones.len() == b.zones.len()
                && a.zones.iter().zip(&b.zones).all(|(a, b)| {
                    (a.area, a.at, a.callout, a.icon) == (b.area, b.at, b.callout, b.icon)
                        && a.name == b.name
                })
        })
}
