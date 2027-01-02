//! The close view of a planet, fleet or station, with its landing zones.

use std::sync::Arc;

use bevy::math::Vec2;

use super::stage::{ClipId, Frame};
use super::strings::{Colours, Line, MapStrings, grouped};
use super::text::TextContent;
use super::types::{EventInfo, MapAction, MapData, PlaceInfo, ZoneInfo};
use super::widgets::places::{
    Known, PlaceButton, event_icon, event_number, is_shared, mission_marks, tooltip,
};
use super::widgets::{
    BarPart, Button, ClikButton, List, PointerEvent, Scene, TextArea, TipPlace, escape,
    virtual_stage, write_button_text,
};

/// The size of the landing zone buttons in percent.
const ZONE_SCALE: f32 = 130.0;
/// The side of the place's picture.
const PICTURE_SIZE: f32 = 1024.0;
/// How much wider the light behind the title is than the title.
const TITLE_GLOW: f32 = 350.0;
/// How much wider the box behind a label is than the label.
const LABEL_BOX: f32 = 60.0;
/// The game's sign for credits.
const CREDITS_SIGN: char = '\u{a4}';

/// A part of the close view that takes the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PlanetPart {
    /// A landing zone, by its place in the list.
    Zone(usize),
    Travel,
    Codex(BarPart),
    Events(BarPart),
    /// A row of the list of events.
    Row(usize),
}

/// Whether the player can travel to a landing zone. The first reason that fits
/// counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trip {
    AlreadyThere,
    Prohibited,
    TooExpensive,
    Possible,
}

impl Trip {
    fn to(zone: &ZoneInfo, here: Option<u64>, credits: i64) -> Self {
        if here == Some(zone.area) {
            Self::AlreadyThere
        } else if !zone.open {
            Self::Prohibited
        } else if credits < zone.cost {
            Self::TooExpensive
        } else {
            Self::Possible
        }
    }

    fn reason(self) -> Option<Line> {
        match self {
            Self::AlreadyThere => Some(Line::AtThisPlace),
            Self::Prohibited => Some(Line::Prohibited),
            Self::TooExpensive => Some(Line::CannotAfford),
            Self::Possible => None,
        }
    }
}

/// The landing zone that is chosen when the view opens without one.
///
/// The game goes through the landing zones from the last to the first. So the
/// last one with a group member wins, and the first one of all is the last
/// resort.
fn default_zone(place: &PlaceInfo, here: Option<u64>) -> Option<usize> {
    let with_area = |area: u64| place.zones.iter().position(|z| z.area == area);
    here.and_then(with_area)
        .or_else(|| place.zones.iter().rposition(|z| !z.group.is_empty()))
        .or_else(|| with_area(place.area))
        .or((!place.zones.is_empty()).then_some(0))
}

/// Every event of a place in the order of the list.
///
/// The game compares the numbers of the icons as text. Events with the same
/// number keep the order of their landing zones, from the last to the first.
fn listed_events(place: &PlaceInfo) -> Vec<EventInfo> {
    let mut events: Vec<_> = place
        .zones
        .iter()
        .rev()
        .flat_map(|z| z.events.iter().cloned())
        .collect();
    events.sort_by_cached_key(|e| e.icon.to_string());
    events
}

/// The line with the levels. `None` leaves the old line in place, as in SWTOR.
fn levels_line(strings: &MapStrings, min: u32, max: u32) -> Option<String> {
    match (min, max) {
        (0, 0) => Some(strings.get(Line::AnyLevel).to_string()),
        (0, _) | (_, 0) => None,
        _ if min == max => Some(strings.with(Line::Level, &[&min.to_string()])),
        _ => Some(strings.with(Line::Levels, &[&min.to_string(), &max.to_string()])),
    }
}

fn faction_colour(colours: &Colours, faction: u8) -> [u8; 3] {
    match faction {
        2 => colours.republic,
        3 => colours.empire,
        4 => colours.zakuul,
        5 => colours.contested,
        _ => colours.label,
    }
}

/// The tooltip of a row in the list of events.
fn event_tooltip(strings: &MapStrings, event: &EventInfo) -> String {
    const WHITE: &str = "#AEF1FC";
    const BLUE: &str = "#21BDDF";
    let title = escape(&event.title);
    let kind = escape(strings.get(Line::EncounterType));
    let who = escape(strings.get(if is_shared(event) {
        Line::SharedEncounter
    } else {
        Line::PersonalEncounter
    }));
    let time = if event.seconds_left > 0 {
        let label = escape(&strings.with(Line::TimeRemaining, &[""]));
        let time = strings.tooltip_timer(event.seconds_left);
        format!("<font color=\"{WHITE}\">{label}</font> {time}\n")
    } else {
        String::new()
    };
    format!(
        "<font color=\"{WHITE}\" size=\"14\">{title}</font>\n\
         <font color=\"{BLUE}\"><font color=\"{WHITE}\">{kind}</font>{who}\n{time}\n{}</font>",
        event.description
    )
}

/// The close view that is on the screen.
#[derive(Debug)]
pub(super) struct PlanetView {
    data: Arc<MapData>,
    /// The place's position in the data.
    place: usize,
    /// The place's own movie.
    movie: ClipId,
    background: Option<ClipId>,
    container: Option<ClipId>,
    hud: ClipId,
    /// In the order of the data.
    zones: Vec<PlaceButton>,
    selected: Option<usize>,
    travel: Option<Button>,
    codex: Option<TextArea>,
    events: Vec<EventInfo>,
    list: Option<List>,
    /// The clip of each row that takes the pointer.
    rows: Vec<Option<ClikButton>>,
}

/// The address of a place's picture, from the bare name in the game's table.
fn picture_address(name: &str) -> String {
    format!("img://gfx/galaxymap/{name}.dds")
}

impl PlanetView {
    /// Opens the view in the clip `parent`. `ask` is the landing zone to
    /// choose.
    pub(super) fn open(
        scene: &mut Scene,
        strings: &MapStrings,
        parent: ClipId,
        data: Arc<MapData>,
        place: usize,
        ask: Option<u64>,
    ) -> Option<Self> {
        let info = data.places.get(place)?;
        let Some(symbol) = scene.library.root(&info.movie) else {
            bevy::log::warn!("galaxy map: the movie {} is missing", info.movie);
            return None;
        };
        let movie = scene.stage.attach(parent, &symbol, "LocationDisplay");
        let base = scene.find(movie, "LocationDisplayBase").unwrap_or(movie);
        let Some(hud) = scene.find(base, "mc_locContainerMC.mc_locHUD") else {
            bevy::log::warn!("galaxy map: the movie {} has no text", info.movie);
            scene.stage.remove(movie);
            return None;
        };
        let mut view = Self {
            place,
            movie,
            background: scene.find(base, "mc_bgMC"),
            container: scene.find(base, "mc_locContainerMC"),
            hud,
            zones: Vec::new(),
            selected: None,
            travel: None,
            codex: None,
            events: listed_events(info),
            list: None,
            rows: Vec::new(),
            data: data.clone(),
        };
        view.fill_hud(scene, strings);

        let content = scene.find(base, "mc_locContainerMC.mc_lzAndImageContainerMC");
        if let Some(content) = content {
            if let Some(holder) = scene.find(content, "mc_lzIconContainerMC") {
                view.make_zones(scene, holder);
            }
            if let Some(holder) = scene.find(content, "mc_imageContainerMC")
                && let Some(pixels) = (scene.pictures)(&picture_address(&info.image))
            {
                let size = Vec2::splat(PICTURE_SIZE);
                scene.stage.attach_pixels(holder, "image", pixels, size);
            }
        }
        // SWTOR chooses nothing when it is asked for a landing zone that the
        // place does not have. OpenHero can ask for the place itself, so the
        // usual choice stands in.
        let chosen = ask
            .and_then(|area| info.zones.iter().position(|z| z.area == area))
            .or_else(|| default_zone(info, data.here));
        if let Some(zone) = chosen {
            view.select(scene, strings, zone);
        }
        view.resize(scene);
        Some(view)
    }

    pub(super) fn close(self, scene: &mut Scene) {
        scene.hide_tooltip();
        scene.stage.remove(self.movie);
    }

    pub(super) fn info(&self) -> &PlaceInfo {
        &self.data.places[self.place]
    }

    pub(super) fn selected_area(&self) -> Option<u64> {
        Some(self.info().zones.get(self.selected?)?.area)
    }

    /// Writes the texts that do not depend on the landing zone.
    fn fill_hud(&mut self, scene: &mut Scene, strings: &MapStrings) {
        let hud = self.hud;
        if let Some(field) = scene.find(hud, "cntCodexAndEvents.cntCodex.tfCodex") {
            let look = scene.stage.field_look(field);
            let text = strings.get(Line::Codex).to_string();
            let html = true;
            scene
                .stage
                .set_field(field, TextContent { look, html, text });
        }
        let events = strings.get(Line::Events).to_uppercase();
        scene.write_at(hud, "cntCodexAndEvents.cntEvents.tfEvents", &events);
        scene.write_at(hud, "tfDetails", strings.get(Line::Details));

        if let Some(codex) = scene.find(hud, "cntCodexAndEvents.cntCodex") {
            let bar = scene.find(codex, "sb");
            self.codex = scene
                .find(codex, "taDesc")
                .and_then(|text| TextArea::new(scene, text, bar));
        }
        self.make_events(scene, strings);

        if let Some(clip) = scene.find(hud, "mc_btnTravel") {
            let mut travel = Button::new(scene, clip);
            travel.sounds.press = None;
            travel.sounds.release = None;
            self.travel = Some(travel);
            if let Some(label) = scene.find(clip, "mc_txtbxBtnTravelLabel") {
                let text = strings.get(Line::TravelNow);
                write_button_text(scene, label, text, strings.colours.label);
            }
        }
    }

    fn make_events(&mut self, scene: &mut Scene, strings: &MapStrings) {
        let Some(holder) = scene.find(self.hud, "cntCodexAndEvents.cntEvents") else {
            return;
        };
        let Some(clip) = scene.find(holder, "lst") else {
            return;
        };
        let Some(row) = scene.symbol("bwaui_galaxymap_shared", "eventNestedRenderer") else {
            return;
        };
        let bar = scene.find(holder, "sb");
        let mut list = List::new(scene, clip, bar, &row);
        list.set_items(scene, self.events.len());
        self.rows = list
            .rows
            .iter()
            .map(|row| scene.find(*row, "btnHit").map(ClikButton::new))
            .collect();
        self.list = Some(list);
        self.fill_rows(scene, strings);
    }

    fn fill_rows(&self, scene: &mut Scene, strings: &MapStrings) {
        let Some(list) = &self.list else { return };
        for (i, row) in list.rows.iter().enumerate() {
            let event = self.events.get(list.first + i);
            scene.stage.set_visible(*row, event.is_some());
            if let Some(event) = event {
                if let Some(field) = scene.find(*row, "textField") {
                    // A long title gets smaller letters.
                    let mut look = scene.stage.field_look(field);
                    look.shrink = true;
                    let (html, text) = (false, event.title.clone());
                    let content = TextContent { look, html, text };
                    scene.stage.set_field(field, content);
                }
                scene.write_at(*row, "tfTimer", &strings.timer(event.seconds_left));
                scene.stop_at(*row, "icon", Frame::Label(&event_icon(event)));
            }
        }
    }

    /// Makes the buttons of the landing zones, from the last to the first. So
    /// earlier landing zones are above later ones.
    fn make_zones(&mut self, scene: &mut Scene, holder: ClipId) {
        let Some(symbol) = scene.symbol("bwaui_galaxymap_shared", "locationButtonLZ") else {
            return;
        };
        let data = self.data.clone();
        let mut zones = Vec::new();
        for (i, zone) in self.info().zones.iter().enumerate().rev() {
            let name = format!("locationButtonLZ{i}");
            let clip = scene.stage.attach(holder, &symbol, &name);
            scene.stage.set_scale(clip, Vec2::splat(ZONE_SCALE));
            let mut button = PlaceButton::new(scene, clip, &zone.name, zone.at, zone.callout);
            show_selected(scene, &mut button, false);
            button.set_group(scene, &data.player, zone.group.iter());
            update_zone_icon(scene, &button, zone);
            if let (Some(callout), Some(label)) = (button.callout, button.label(scene))
                && let Some(back) = scene.find(callout, "mc_titleBackgroundMC")
            {
                let width = button.label_width + LABEL_BOX;
                let x = scene.stage.position(label).x - width * 0.5;
                let y = scene.stage.position(back).y;
                scene.set_width(back, width);
                scene.stage.set_position(back, Vec2::new(x, y));
            }
            zones.push(button);
        }
        zones.reverse();
        self.zones = zones;
    }

    /// Takes new data for the same places. SWTOR changes only the icons while
    /// the view is open. The texts change with the next choice of a landing
    /// zone.
    pub(super) fn set_data(&mut self, scene: &mut Scene, data: Arc<MapData>) {
        self.data = data;
        let data = self.data.clone();
        for (button, zone) in self.zones.iter_mut().zip(&data.places[self.place].zones) {
            button.set_group(scene, &data.player, zone.group.iter());
            update_zone_icon(scene, button, zone);
        }
    }

    pub(super) fn resize(&mut self, scene: &mut Scene) {
        let (_, stage) = virtual_stage(scene.size);
        if let Some(container) = self.container {
            scene.stage.set_position(container, stage * 0.5);
        }
        scene.stage.set_position(self.hud, Vec2::ZERO);
        if let Some(background) = self.background {
            scene.stage.set_size(background, stage);
        }
        self.lay_out(scene);
    }

    /// The codex has another place when there are no events.
    fn lay_out(&self, scene: &mut Scene) {
        let frame = if self.events.is_empty() {
            "codex"
        } else {
            "codexAndEvents"
        };
        scene.stop_at(self.hud, "cntCodexAndEvents", Frame::Label(frame));
    }

    /// Chooses a landing zone and shows its details.
    fn select(&mut self, scene: &mut Scene, strings: &MapStrings, index: usize) {
        if index >= self.info().zones.len() {
            return;
        }
        if let Some(old) = self.selected.and_then(|i| self.zones.get_mut(i)) {
            show_selected(scene, old, false);
        }
        self.selected = Some(index);
        if let Some(new) = self.zones.get_mut(index) {
            show_selected(scene, new, true);
        }
        self.update_hud(scene, strings, index);
    }

    fn update_hud(&mut self, scene: &mut Scene, strings: &MapStrings, index: usize) {
        let data = self.data.clone();
        let place = &data.places[self.place];
        let zone = &place.zones[index];
        let hud = self.hud;

        if let Some(title) = scene.find(hud, "tfPOI") {
            scene.write(title, &zone.name.to_uppercase());
            let width = scene.stage.text_size(title).x + TITLE_GLOW;
            if let Some(glow) = scene.find(hud, "mc_locTitleGlow") {
                scene.set_width(glow, width);
            }
        }
        if let Some(codex) = &mut self.codex {
            codex.set_markup(scene, &zone.description);
        }
        let region = strings.with(Line::Region, &[&place.region_name]);
        scene.write_at(hud, "tfRegion", &region);
        if let Some(levels) = levels_line(strings, zone.min_level, zone.max_level) {
            scene.write_at(hud, "tfLZLevels", &levels);
        }
        scene.write_at(hud, "tfTravelDistance", &zone.distance);
        // No movie of the game has this line now, but the game still fills it.
        let from = data
            .here
            .and_then(|area| zone_in(&data, area))
            .map_or(strings.get(Line::Space), |z| z.name.as_str());
        let trip = strings.with(Line::FromTo, &[from, &zone.name]);
        scene.write_at(hud, "tfTravelLocation", &trip);
        scene.show(hud, "tfTravelLocation", data.here != Some(zone.area));

        self.show_faction(scene, strings, zone);
        self.update_travel(scene, strings, zone);
        self.lay_out(scene);
    }

    fn show_faction(&self, scene: &mut Scene, strings: &MapStrings, zone: &ZoneInfo) {
        scene.write_at(
            self.hud,
            "tfLZFactionLabel",
            strings.get(Line::ControlledBy),
        );
        let badge = Frame::Number(u16::from(zone.faction.max(1)));
        scene.stop_at(self.hud, "mc_lzFactionBadge", badge);
        let Some(field) = scene.find(self.hud, "tfLZFaction") else {
            return;
        };
        let mut look = scene.stage.field_look(field);
        let [r, g, b] = faction_colour(&strings.colours, zone.faction);
        look.colour = [r, g, b, look.colour[3]];
        let (html, text) = (false, zone.faction_name.clone());
        scene
            .stage
            .set_field(field, TextContent { look, html, text });
        if let Some(label) = scene.find(self.hud, "tfLZFactionLabel") {
            let x = scene.stage.position(label).x + scene.stage.size(label).x + 5.0;
            let y = scene.stage.position(field).y;
            scene.stage.set_position(field, Vec2::new(x, y));
        }
    }

    fn update_travel(&mut self, scene: &mut Scene, strings: &MapStrings, zone: &ZoneInfo) {
        let Some(button) = &mut self.travel else {
            return;
        };
        let trip = Trip::to(zone, self.data.here, self.data.credits);
        // The button keeps the old price for the other two reasons, as in
        // SWTOR.
        let colour = match trip {
            Trip::Possible => Some(strings.colours.credits),
            Trip::TooExpensive => Some(strings.colours.credits_short),
            Trip::AlreadyThere | Trip::Prohibited => None,
        };
        if let Some(colour) = colour
            && let Some(cost) = scene.find(button.clip, "mc_txtbxBtnTravelCost")
        {
            let text = format!("{CREDITS_SIGN}{}", grouped(zone.cost));
            write_button_text(scene, cost, &text, colour);
        }
        let reason = trip.reason();
        button.set_disabled(scene, reason.is_some());
        button.set_disabled_tooltip(scene, reason.map_or("", |line| strings.get(line)));
    }

    /// The clips that take the pointer.
    pub(super) fn targets(&self) -> Vec<(ClipId, PlanetPart)> {
        let mut out = Vec::new();
        for (i, zone) in self.zones.iter().enumerate() {
            out.extend(zone.button.hotspot.map(|clip| (clip, PlanetPart::Zone(i))));
        }
        let travel = self.travel.as_ref().and_then(|button| button.hotspot);
        out.extend(travel.map(|clip| (clip, PlanetPart::Travel)));
        if let Some(codex) = &self.codex {
            let parts = codex.targets().into_iter();
            out.extend(parts.map(|(clip, part)| (clip, PlanetPart::Codex(part))));
        }
        if !self.events.is_empty()
            && let Some(list) = &self.list
        {
            let parts = list.targets().into_iter();
            out.extend(parts.map(|(clip, part)| (clip, PlanetPart::Events(part))));
            for (i, row) in self.rows.iter().enumerate() {
                if list.first + i < self.events.len() {
                    out.extend(row.as_ref().map(|row| (row.clip, PlanetPart::Row(i))));
                }
            }
        }
        out
    }

    pub(super) fn pointer(
        &mut self,
        scene: &mut Scene,
        strings: &MapStrings,
        part: PlanetPart,
        event: PointerEvent,
    ) {
        match part {
            PlanetPart::Zone(i) => self.zone_pointer(scene, strings, i, event),
            PlanetPart::Travel => {
                let acts = self
                    .travel
                    .as_mut()
                    .is_some_and(|button| button.pointer(scene, event));
                if acts
                    && event == PointerEvent::Release
                    && let Some(area) = self.selected_area()
                {
                    scene.actions.push(MapAction::Travel(area));
                }
            }
            PlanetPart::Codex(bar) => {
                if let Some(codex) = &mut self.codex {
                    codex.pointer(scene, bar, event);
                }
            }
            PlanetPart::Events(bar) => {
                let list = self.list.as_mut();
                if list.is_some_and(|list| list.pointer(scene, bar, event)) {
                    self.fill_rows(scene, strings);
                }
            }
            PlanetPart::Row(i) => self.row_pointer(scene, strings, i, event),
        }
    }

    fn zone_pointer(
        &mut self,
        scene: &mut Scene,
        strings: &MapStrings,
        index: usize,
        event: PointerEvent,
    ) {
        let Some(zone) = self.zones.get_mut(index) else {
            return;
        };
        if !zone.button.pointer(scene, event) {
            return;
        }
        match event {
            PointerEvent::RollOver => {
                let data = self.data.clone();
                let Some(zone) = self.info().zones.get(index) else {
                    return;
                };
                let (group, missions) = (zone.group.iter(), zone.missions.iter());
                let text = tooltip(strings, &data.player, group, missions);
                scene.show_tooltip(&text, TipPlace::Mouse);
            }
            PointerEvent::Release => self.select(scene, strings, index),
            PointerEvent::Press => {}
            // A pointer that comes back with the button down shows no tooltip.
            PointerEvent::RollOut
            | PointerEvent::DragOut
            | PointerEvent::DragOver
            | PointerEvent::ReleaseOutside => scene.hide_tooltip(),
        }
    }

    fn row_pointer(
        &mut self,
        scene: &mut Scene,
        strings: &MapStrings,
        index: usize,
        event: PointerEvent,
    ) {
        if let Some(Some(row)) = self.rows.get_mut(index) {
            row.pointer(scene, event);
        }
        match event {
            PointerEvent::RollOver => {
                let first = self.list.as_ref().map_or(0, |list| list.first);
                if let Some(info) = self.events.get(first + index) {
                    scene.show_tooltip(&event_tooltip(strings, info), TipPlace::Mouse);
                }
            }
            PointerEvent::RollOut | PointerEvent::DragOut => scene.hide_tooltip(),
            _ => {}
        }
    }

    pub(super) fn mouse_moved(&mut self, scene: &mut Scene, strings: &MapStrings) {
        if let Some(codex) = &mut self.codex {
            codex.mouse_moved(scene);
        }
        let list = self.list.as_mut();
        if list.is_some_and(|list| list.mouse_moved(scene)) {
            self.fill_rows(scene, strings);
        }
    }

    pub(super) fn mouse_released(&mut self) {
        if let Some(codex) = &mut self.codex {
            codex.mouse_released();
        }
        if let Some(list) = &mut self.list {
            list.mouse_released();
        }
    }

    pub(super) fn wheel(
        &mut self,
        scene: &mut Scene,
        strings: &MapStrings,
        at: Vec2,
        notches: f32,
    ) {
        if let Some(codex) = &mut self.codex
            && codex.wheel(scene, at, notches)
        {
            return;
        }
        if self.events.is_empty() {
            return;
        }
        let list = self.list.as_mut();
        if list.is_some_and(|list| list.wheel(scene, at, notches)) {
            self.fill_rows(scene, strings);
        }
    }

    pub(super) fn tick(&mut self, scene: &mut Scene, strings: &MapStrings, ms: f64) {
        if let Some(codex) = &mut self.codex {
            codex.tick(scene, ms);
        }
        let list = self.list.as_mut();
        if list.is_some_and(|list| list.tick(scene, ms)) {
            self.fill_rows(scene, strings);
        }
    }

    /// The landing zones that can be chosen, with their clips.
    pub(super) fn open_zones(&self) -> impl Iterator<Item = (usize, &ZoneInfo, ClipId)> {
        self.zones
            .iter()
            .zip(&self.info().zones)
            .enumerate()
            .filter(|(_, (_, zone))| !is_battle(zone))
            .filter_map(|(i, (button, zone))| Some((i, zone, button.button.hotspot?)))
    }

    /// The clip of the travel button that takes the pointer, and whether the
    /// button is off.
    pub(super) fn travel_button(&self) -> Option<(ClipId, bool)> {
        let travel = self.travel.as_ref()?;
        Some((travel.hotspot?, travel.disabled))
    }

    #[cfg(test)]
    pub(super) fn hud(&self) -> ClipId {
        self.hud
    }
}

fn zone_in(data: &MapData, area: u64) -> Option<&ZoneInfo> {
    let mut zones = data.places.iter().flat_map(|place| &place.zones);
    zones.find(|zone| zone.area == area)
}

fn is_battle(zone: &ZoneInfo) -> bool {
    zone.icon == 2
}

/// Shows or hides the rings around a landing zone and the frame of its label.
fn show_selected(scene: &mut Scene, zone: &mut PlaceButton, selected: bool) {
    zone.button.selected = selected;
    let clip = zone.button.clip;
    scene.show(clip, "mc_selectedReticleMC", selected);
    if selected {
        scene.play_from(clip, "mc_selectedReticleMC", Frame::Label("intro"));
    }
    if let Some(callout) = zone.callout {
        let frame = if selected { "selected" } else { "default" };
        scene.stop_at(callout, "mc_titleBackgroundMC", Frame::Label(frame));
    }
}

/// A landing zone's icon depends on its missions alone. Its events only add
/// their number to the icon's name.
fn update_zone_icon(scene: &mut Scene, button: &PlaceButton, zone: &ZoneInfo) {
    let marks = zone.missions.iter().map(mission_marks).max().unwrap_or(0);
    button.set_icon(scene, marks, event_number(zone, Known::Events));
    // Space battles have no landing zone to show.
    scene
        .stage
        .set_visible(button.button.clip, !is_battle(zone));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone(area: u64) -> ZoneInfo {
        ZoneInfo {
            area,
            open: true,
            ..Default::default()
        }
    }

    fn place(area: u64, zones: &[u64]) -> PlaceInfo {
        PlaceInfo {
            area,
            zones: zones.iter().map(|area| zone(*area)).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn the_players_own_landing_zone_is_chosen_first() {
        let mut place = place(7, &[5, 6, 7, 8]);
        place.zones[0].group.push("Kira".into());
        assert_eq!(default_zone(&place, Some(6)), Some(1));
        assert_eq!(default_zone(&place, Some(99)), Some(0));
    }

    #[test]
    fn the_last_landing_zone_with_a_group_member_wins() {
        let mut place = place(7, &[5, 6, 7, 8]);
        place.zones[0].group.push("Kira".into());
        place.zones[3].group.push("Doc".into());
        assert_eq!(default_zone(&place, None), Some(3));
    }

    #[test]
    fn the_places_own_id_and_then_the_first_zone_are_the_last_choices() {
        assert_eq!(default_zone(&place(7, &[5, 6, 7, 8]), None), Some(2));
        assert_eq!(default_zone(&place(1, &[5, 6]), None), Some(0));
        assert_eq!(default_zone(&place(1, &[]), None), None);
    }

    #[test]
    fn the_first_reason_against_a_trip_counts() {
        let mut target = zone(5);
        target.cost = 100;
        assert_eq!(Trip::to(&target, None, 100), Trip::Possible);
        assert_eq!(Trip::to(&target, None, 99), Trip::TooExpensive);
        target.open = false;
        assert_eq!(Trip::to(&target, None, 99), Trip::Prohibited);
        assert_eq!(Trip::to(&target, Some(5), 99), Trip::AlreadyThere);
        assert_eq!(Trip::Possible.reason(), None);
    }

    #[test]
    fn the_levels_line_follows_the_games_rules() {
        let strings = MapStrings::english();
        let line = |min, max| levels_line(&strings, min, max);
        assert_eq!(line(0, 0).as_deref(), Some("Level: Any"));
        assert_eq!(line(1, 10).as_deref(), Some("Levels: 1-10"));
        assert_eq!(line(80, 80).as_deref(), Some("Level 80"));
        assert_eq!(line(5, 0), None);
        assert_eq!(line(0, 5), None);
    }

    #[test]
    fn events_are_sorted_by_their_icon_as_text() {
        let event = |icon, title: &str| EventInfo {
            icon,
            title: title.into(),
            ..Default::default()
        };
        let mut place = place(1, &[1, 2]);
        place.zones[0].events = vec![event(2, "a"), event(10, "b")];
        place.zones[1].events = vec![event(2, "c"), event(1, "d")];
        let titles: Vec<_> = listed_events(&place).into_iter().map(|e| e.title).collect();
        assert_eq!(titles, ["d", "b", "c", "a"]);
    }

    #[test]
    fn an_event_without_a_timer_shows_no_time() {
        let strings = MapStrings::english();
        let mut event = EventInfo {
            title: "Raid".into(),
            description: "Help.".into(),
            ..Default::default()
        };
        assert!(!event_tooltip(&strings, &event).contains("Time Remaining"));
        event.seconds_left = 1_200;
        let text = event_tooltip(&strings, &event);
        assert!(text.contains("Time Remaining: </font> 20m\n\nHelp."));
        assert!(text.contains("Personal Encounter\n"));
    }
}
