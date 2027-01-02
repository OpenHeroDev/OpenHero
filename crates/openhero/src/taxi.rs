//! SWTOR's taxis. Using a taxi pad opens the HUD's own taxi window
//! (`UI.Window.TaxiWindow`, drawn by `bwaui_taxi`) over the area's map: the
//! area's terminals, the routes between them and each one's fare from here.
//! Clicking one (`cmdTakeTaxiRoute`) pays the fare and flies the player
//! there along the routes' own area paths. A terminal can only be flown to
//! once the character has been to it, as in the game ("You've discovered a
//! new taxi terminal"), or when a mission's task is to take a taxi there;
//! the ones found are kept with the character.
//!
//! The network is read from the game's data ([`swtor_world::taxi`]).

use std::collections::{HashSet, VecDeque};
use std::sync::Mutex;

use bevy::prelude::*;
use flash_hud::Value;
use swtor_world::taxi::{Terminal, fare, route};

use crate::Game;
use crate::flash::Overlay;
use crate::hydra_runner::travel_requests::{self, TaxiRequest};

/// `TaxiWindow.TERMINAL_*`: where the player stands, one they can fly to,
/// and one they cannot (yet).
const TERMINAL_ORIGIN: f64 = 0.0;
const TERMINAL_CONNECTED: f64 = 1.0;
const TERMINAL_DISCONNECTED: f64 = 2.0;
/// How close a pad has to be to be the one used, and to be discovered, in
/// metres.
const PAD_REACH: f32 = 15.0;
/// How fast a taxi flies, in metres a second.
const SPEED: f32 = 22.0;
/// The credits a character starts with: the HUD shows the same.
pub(crate) const START_CREDITS: i64 = 10_000;

/// Credits earned from missions and loot before `taxi::track` drains them.
static PENDING_CREDITS: std::sync::Mutex<i64> = std::sync::Mutex::new(0);

/// Queues earned credits to be added to [`Taxis`] on the next update tick.
pub(crate) fn queue_credits(amount: i64) {
    if amount <= 0 {
        return;
    }
    if let Ok(mut pending) = PENDING_CREDITS.lock() {
        *pending = pending.saturating_add(amount);
    }
}

fn take_pending_credits() -> i64 {
    let Ok(mut pending) = PENDING_CREDITS.lock() else {
        return 0;
    };
    std::mem::take(&mut *pending)
}

/// Adds the queued credits to the character's. Returns how many there were.
pub(crate) fn drain_pending_credits(taxis: &mut Taxis) -> i64 {
    let earned = take_pending_credits();
    if earned > 0 {
        let total = taxis.credits().saturating_add(earned);
        taxis.set_credits(total);
    }
    earned
}

/// A pad the player used, by its place (metres): set by the interaction,
/// taken by [`open`].
static USED: Mutex<Option<[f32; 3]>> = Mutex::new(None);
/// The terminal the player clicked in the window, by the window's id.
static PICKED: Mutex<Option<u32>> = Mutex::new(None);
/// The window was closed.
static CLOSED: Mutex<bool> = Mutex::new(false);
/// The `tax.*` record of the terminal the last ride landed at, until the
/// missions have seen it (`take_arrival`).
static ARRIVED: Mutex<Option<String>> = Mutex::new(None);

/// The terminal the last taxi ride landed at, once.
pub(crate) fn take_arrival() -> Option<String> {
    ARRIVED.lock().ok().and_then(|mut a| a.take())
}

/// The player used a taxi pad at `at`.
pub(crate) fn use_pad(at: [f32; 3]) {
    if let Ok(mut u) = USED.lock() {
        *u = Some(at);
    }
}

/// The player uses the pad they stand at (the test script's `taxi:open`).
pub(crate) fn use_pad_here() {
    use_pad([f32::NAN; 3]);
}

/// The player clicked a terminal (`cmdTakeTaxiRoute`).
pub(crate) fn pick(id: u32) {
    if let Ok(mut p) = PICKED.lock() {
        *p = Some(id);
    }
}

/// The window was closed (`hideTaxiMap`).
pub(crate) fn close() {
    if let Ok(mut c) = CLOSED.lock() {
        *c = true;
    }
}

/// The area's taxi network, read once per area, and what the player has
/// of it.
#[derive(Resource)]
pub(crate) struct Taxis {
    area: String,
    terminals: Vec<Terminal>,
    /// The terminals the character has been to, by record name.
    discovered: HashSet<String>,
    /// The terminals a held mission sends the player to by taxi, when the
    /// window last opened.
    sent: HashSet<String>,
    /// For whom `discovered` was read.
    toon: Option<u32>,
    /// The character has no taxi record yet: the terminal they first
    /// arrive at is theirs, as a new character's starting outpost is.
    fresh: bool,
    /// The character's credits, kept with them.
    credits: i64,
    /// The HUD shows this character's credits.
    money_shown: bool,
    /// Bumped whenever `terminals`, `discovered`, or `toon` reloads or mutates.
    generation: u64,
    /// The terminals a script locked, by record name. They are kept with the
    /// character. A locked terminal can be found but not flown to.
    locked: HashSet<String>,
    /// The rides scripts asked for that have not left yet.
    waiting: VecDeque<Waiting>,
    /// The player is on board for the next waiting ride: they used a taxi
    /// pad, or a scripted ride just ended.
    boarded: bool,
    /// The character's credits and terminals were read once for `toon`.
    read: bool,
    /// A save slot was loaded, so the window and the ride of before go.
    left_behind: bool,
    /// The credits changed while a scene held saving back.
    credits_unsaved: bool,
    /// The found terminals changed while a scene held saving back.
    terminals_unsaved: bool,
}

/// A ride a script asked for.
struct Waiting {
    from: String,
    to: String,
    /// It waits until the player boards.
    held: bool,
    /// Its flight, once read.
    flight: Option<Flight>,
}

/// A scripted flight between two terminals that need not be on any map.
#[derive(Debug, Clone, PartialEq)]
struct Flight {
    /// The way it flies, in metres. It ends where the player steps off.
    line: Vec<Vec3>,
    vehicle: swtor_world::taxi::Vehicle,
}

impl Default for Taxis {
    fn default() -> Self {
        Self {
            area: String::new(),
            terminals: Vec::new(),
            discovered: HashSet::new(),
            sent: HashSet::new(),
            toon: None,
            fresh: false,
            credits: START_CREDITS,
            money_shown: false,
            generation: 0,
            locked: HashSet::new(),
            waiting: VecDeque::new(),
            boarded: false,
            read: false,
            left_behind: false,
            credits_unsaved: false,
            terminals_unsaved: false,
        }
    }
}

impl Taxis {
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether the credits and terminals held are those of `toon`.
    pub(crate) fn is_read_for(&self, toon: Option<u32>) -> bool {
        self.read && self.toon == toon
    }

    /// Forgets the rides that have not left yet.
    fn drop_rides(&mut self) {
        self.waiting.clear();
        self.boarded = false;
    }

    fn by_id(&self, id: u64) -> Option<&Terminal> {
        self.terminals.iter().find(|t| t.id == id)
    }

    /// The window's id for a terminal: its place in the list, from 1.
    fn ui_id(&self, id: u64) -> f64 {
        self.terminals
            .iter()
            .position(|t| t.id == id)
            .map_or(0.0, |i| (i + 1) as f64)
    }

    /// The area and character a window or ride belongs to.
    fn held(&self) -> (String, Option<u32>) {
        (self.area.clone(), self.toon)
    }

    fn known(&self, t: &Terminal) -> bool {
        self.discovered.contains(&t.record)
    }

    /// Whether the character has been to the terminal `tax_id` (a `tax.*`
    /// record id), for the map's taxi icons. One this area does not hold
    /// counts as known.
    pub(crate) fn knows(&self, tax_id: u64) -> bool {
        self.by_id(tax_id).is_none_or(|t| self.known(t))
    }

    /// A terminal's on-screen name ("Jedi Temple Speeder").
    pub(crate) fn name_of(&self, tax_id: u64) -> Option<&str> {
        self.by_id(tax_id).map(|t| t.name.as_str())
    }

    /// Whether the character can fly from `from` to `t`: they have been
    /// there, or it is a free flight from here. A free flight is a starting
    /// shuttle (Tython's Jedi Retreat hangar and Gnarls Outpost, both
    /// ways), flown before the character has been anywhere. A mission that
    /// says to take a taxi somewhere opens the way there too (the Sith
    /// Warrior's to Korriban's Lower Wilds).
    fn open_to(&self, from: u64, t: &Terminal) -> bool {
        if self.locked.contains(&t.record) {
            return false;
        }
        self.known(t)
            || self.sent.contains(&t.record)
            || self
                .by_id(from)
                .is_some_and(|f| f.routes.iter().any(|r| r.to == t.id && r.cost == 0))
    }

    /// Applies the unlocks and locks scripts asked for. Answers whether any
    /// changed what the character can fly to.
    fn change_terminals(&mut self, requests: Vec<TaxiRequest>) -> bool {
        let mut changed = false;
        for request in requests {
            changed |= match request {
                TaxiRequest::Unlock(record) => {
                    let record = record.trim().to_ascii_lowercase();
                    let was_locked = self.locked.remove(&record);
                    self.discovered.insert(record) || was_locked
                }
                TaxiRequest::Lock(record) => self.locked.insert(record.trim().to_ascii_lowercase()),
                TaxiRequest::Take { .. } | TaxiRequest::Queue { .. } => false,
            };
        }
        if changed {
            self.generation = self.generation.wrapping_add(1);
        }
        changed
    }

    /// Puts the rides scripts asked for in line. A ride that starts at once
    /// goes before those that wait for the player to board.
    fn line_up(&mut self, requests: Vec<TaxiRequest>) {
        for request in requests {
            let (from, to, held) = match request {
                TaxiRequest::Take { from, to } => (from, to, false),
                TaxiRequest::Queue { from, to } => (from, to, true),
                TaxiRequest::Unlock(_) | TaxiRequest::Lock(_) => continue,
            };
            let place = if held {
                self.waiting.len()
            } else {
                self.waiting.iter().take_while(|w| !w.held).count()
            };
            self.waiting.insert(
                place,
                Waiting {
                    from,
                    to,
                    held,
                    flight: None,
                },
            );
        }
    }
}

/// A terminal's pad, in metres.
fn pad(t: &Terminal) -> Vec3 {
    Vec3::from(t.at) * swtor_world::spawners::GR2_TO_METRES
}

fn char_id(toon: Option<u32>) -> String {
    toon.map_or_else(
        || swtor_world::save::DEFAULT_CHAR_ID.to_string(),
        |id| id.to_string(),
    )
}

impl Taxis {
    /// The character's credits.
    pub(crate) fn credits(&self) -> i64 {
        self.credits
    }

    /// Sets the character's credits, keeps them and shows them again.
    pub(crate) fn set_credits(&mut self, credits: i64) {
        self.credits = credits;
        self.money_shown = false;
        self.keep_credits();
    }

    /// Writes the credits, or notes that they have to be written once the
    /// scene that holds saving back is over.
    fn keep_credits(&mut self) {
        self.credits_unsaved = crate::flash::saves_held();
        if !self.credits_unsaved {
            save_credits(self);
        }
    }

    /// Writes the found terminals, or notes that they have to be written once
    /// the scene that holds saving back is over.
    fn keep_discovered(&mut self) {
        self.terminals_unsaved = crate::flash::saves_held();
        if !self.terminals_unsaved {
            save_discovered(self);
        }
    }

    /// Writes what a scene held back.
    fn write_unsaved(&mut self) {
        if std::mem::take(&mut self.credits_unsaved) {
            save_credits(self);
        }
        if std::mem::take(&mut self.terminals_unsaved) {
            save_discovered(self);
        }
    }

    /// Returns a sorted list of discovered taxi record names.
    pub(crate) fn discovered_names(&self) -> Vec<String> {
        self.discovered.iter().cloned().collect()
    }

    /// Takes over the found and the locked terminals of the save slot just
    /// loaded. `names` is `None` for a slot without a travel record: then
    /// nothing is found or locked. What scripts asked for before the load is
    /// dropped, and so are the window and the ride under way.
    pub(crate) fn reload_discovered(&mut self, names: Option<Vec<String>>) {
        self.locked = input::settings_dir()
            .map(|dir| load_locked(&dir, &char_id(self.toon)))
            .unwrap_or_default();
        self.take_over(names);
        let _ = travel_requests::take_rides();
        let _ = travel_requests::take_terminal_changes();
    }

    fn take_over(&mut self, names: Option<Vec<String>>) {
        // The slot is no new character, so it gets no first terminal.
        self.fresh = false;
        self.terminals_unsaved = false;
        self.discovered = names.unwrap_or_default().into_iter().collect();
        self.drop_rides();
        self.left_behind = true;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Has the character's credits and terminals read again, after a save
    /// slot replaced their files.
    pub(crate) fn read_again(&mut self) {
        self.read = false;
        self.drop_rides();
        self.left_behind = true;
    }
}

fn save_credits(taxis: &Taxis) {
    let Some(dir) = input::settings_dir() else {
        return;
    };
    let _ = swtor_world::save::SaveProfile::save_credits(&dir, &char_id(taxis.toon), taxis.credits);
}

fn save_discovered(taxis: &Taxis) {
    let Some(dir) = input::settings_dir() else {
        return;
    };
    let names: Vec<String> = taxis.discovered.iter().cloned().collect();
    let _ = swtor_world::save::save_discovered_taxis(&dir, &char_id(taxis.toon), &names);
}

/// The key of a locked terminal's line in the character's `travel.txt`.
const LOCK_KEY: &str = "taxi_lock";

/// The terminals a script locked for the character.
fn load_locked(dir: &std::path::Path, char_id: &str) -> HashSet<String> {
    std::fs::read_to_string(swtor_world::save::travel_path(dir, char_id))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.trim().strip_prefix(LOCK_KEY)?.strip_prefix(' '))
        .map(|record| record.trim().to_string())
        .filter(|record| !record.is_empty())
        .collect()
}

/// Writes the character's locked terminals. The other lines of `travel.txt`
/// stay as they are, and the other writers of the file keep these.
fn write_locked(
    dir: &std::path::Path,
    char_id: &str,
    locked: &HashSet<String>,
) -> std::io::Result<()> {
    let path = swtor_world::save::travel_path(dir, char_id);
    let mut out = match std::fs::read_to_string(&path) {
        Ok(text) => text
            .lines()
            .filter(|line| line.split_whitespace().next() != Some(LOCK_KEY))
            .map(|line| format!("{line}\n"))
            .collect::<String>(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            format!("schema_version = {}\n", swtor_world::save::SCHEMA_VERSION)
        }
        // Writing now would lose the bind points and terminals in the file.
        Err(e) => return Err(e),
    };
    let mut records: Vec<&String> = locked.iter().collect();
    records.sort();
    for record in records {
        out.push_str(&format!("{LOCK_KEY} {record}\n"));
    }
    swtor_world::save::atomic_write_str(&path, &out)
}

/// Reads the area's network when the area changes, and the character's
/// found terminals when the character does; finds the terminals the player
/// walks up to.
#[allow(clippy::too_many_arguments)]
pub(crate) fn track(
    mut taxis: ResMut<Taxis>,
    mut game: ResMut<Game>,
    area: Option<Res<viewer::AreaPlay>>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    walk: Option<Res<viewer::Walk>>,
    time: Res<Time>,
    mut last: Local<f32>,
    loading: Query<(), With<crate::LoadingScreen>>,
) {
    let toon = crate::story::current_toon();
    let held = crate::flash::saves_held();
    // Another character's are written too, before they are gone.
    if !held || taxis.toon != toon {
        taxis.write_unsaved();
    }
    if !taxis.is_read_for(toon) {
        taxis.toon = toon;
        taxis.read = true;
        taxis.drop_rides();
        let id = char_id(toon);
        taxis.credits = input::settings_dir()
            .map(|dir| swtor_world::save::SaveProfile::load_credits(&dir, &id))
            .unwrap_or(START_CREDITS);
        taxis.money_shown = false;
        let saved = input::settings_dir()
            .and_then(|dir| swtor_world::save::load_discovered_taxis(&dir, &id));
        taxis.fresh = toon.is_some() && saved.is_none();
        taxis.discovered = saved.map(|v| v.into_iter().collect()).unwrap_or_default();
        taxis.locked = input::settings_dir()
            .map(|dir| load_locked(&dir, &id))
            .unwrap_or_default();
        taxis.generation = taxis.generation.wrapping_add(1);
    }
    drain_pending_credits(&mut taxis);
    if !held && taxis.change_terminals(travel_requests::take_terminal_changes()) {
        save_discovered(&taxis);
        if let Some(dir) = input::settings_dir()
            && let Err(e) = write_locked(&dir, &char_id(taxis.toon), &taxis.locked)
        {
            warn!("taxis: the locked terminals were not saved: {e}");
        }
    }
    let (Some(area), Some(install), Some(catalog)) = (area, install, catalog) else {
        return;
    };
    if taxis.area != area.id {
        taxis.area = area.id.clone();
        taxis.drop_rides();
        taxis.terminals = swtor_world::taxi::terminals(&install.0, &catalog.0, &area.id);
        taxis.generation = taxis.generation.wrapping_add(1);
        if !taxis.terminals.is_empty() {
            info!(
                "taxis: {} terminal(s) in area {}",
                taxis.terminals.len(),
                area.id
            );
        }
    }
    // Nothing is found until the area is up and the player stands in it.
    if time.elapsed_secs() - *last < 0.5 || !loading.is_empty() {
        return;
    }
    *last = time.elapsed_secs();
    let Some(feet) = walk.and_then(|w| w.feet(&game.world)) else {
        return;
    };
    // A new character starts with the terminal nearest where they arrive.
    if taxis.fresh && !taxis.terminals.is_empty() {
        taxis.fresh = false;
        if let Some(first) = taxis
            .terminals
            .iter()
            .min_by(|a, b| pad(a).distance(feet).total_cmp(&pad(b).distance(feet)))
            .map(|t| t.record.clone())
        {
            if taxis.discovered.insert(first) {
                taxis.generation = taxis.generation.wrapping_add(1);
            }
            taxis.keep_discovered();
        }
    }
    let found: Vec<String> = taxis
        .terminals
        .iter()
        .filter(|t| !taxis.known(t) && pad(t).distance(feet) < PAD_REACH)
        .map(|t| t.record.clone())
        .collect();
    if !found.is_empty() {
        let mut added = false;
        for record in found {
            added |= taxis.discovered.insert(record);
        }
        if added {
            taxis.generation = taxis.generation.wrapping_add(1);
            crate::ui_sound::request("play_gui_interface_taxidiscovery");
        }
        taxis.keep_discovered();
        game.log
            .push("You've discovered a new taxi terminal".into());
    }
}

/// The taxi window, while it is up: the terminal the player stands at.
#[derive(Resource)]
pub(crate) struct TaxiWindow {
    origin: u64,
    /// The area and character it was opened in.
    held: (String, Option<u32>),
}

/// Opens the taxi window when the player uses a pad: the area's terminals
/// on its map, with each one's fare from here.
#[allow(clippy::too_many_arguments)]
pub(crate) fn open(
    mut commands: Commands,
    mut taxis: ResMut<Taxis>,
    mut game: ResMut<Game>,
    overlay: Option<ResMut<Overlay>>,
    window: Option<Res<TaxiWindow>>,
    walk: Option<Res<viewer::Walk>>,
    mut missions: ResMut<crate::combat_input::QuestIndex>,
    ride: Option<Res<TaxiRide>>,
) {
    let Some(at) = USED.lock().ok().and_then(|mut u| u.take()) else {
        return;
    };
    if ride.is_some() {
        return;
    }
    // A ride a script holds leaves when the player boards at any pad.
    if taxis.waiting.iter().any(|w| w.held) {
        taxis.boarded = true;
        return;
    }
    let Some(mut overlay) = overlay else { return };
    let at = if at[0].is_nan() {
        match walk.as_deref().and_then(|w| w.feet(&game.world)) {
            Some(feet) => feet,
            None => return,
        }
    } else {
        Vec3::from(at)
    };
    let Some(origin) = taxis
        .terminals
        .iter()
        .min_by(|a, b| pad(a).distance(at).total_cmp(&pad(b).distance(at)))
        .filter(|t| pad(t).distance(at) < PAD_REACH * 2.0)
        .cloned()
    else {
        game.log.push("This terminal appears to be dead.".into());
        return;
    };
    if window.is_some() {
        return;
    }
    if taxis.discovered.insert(origin.record.clone()) {
        taxis.generation = taxis.generation.wrapping_add(1);
        crate::ui_sound::request("play_gui_interface_taxidiscovery");
        taxis.keep_discovered();
    }
    taxis.sent = missions
        .loaded()
        .map(|m| {
            let records = taxis.terminals.iter().map(|t| &t.record);
            records
                .filter(|t| m.sends_by_transport(&game.world.quests, t))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    // The window draws the World Map's picture (`img://rtt_worldmap`): the
    // area's top page, where its taxi pads are noted, and its bounds, x
    // then z as the World Map places its notes.
    let bounds = crate::flash::show_taxi_map(&mut overlay, pad(&origin))
        .map(|b| b.map(f64::from))
        .or_else(|| {
            overlay
                .last_map_info
                .bounds
                .map(|b| [b[0], b[2], b[3], b[5]])
        });
    let thread = &overlay.thread;
    if let Some(b) = bounds {
        thread.invoke(
            "setTaxiMapCoordinates",
            b.iter().map(|v| Value::Number(*v)).collect(),
        );
    }
    let origin_ui = taxis.ui_id(origin.id);
    for t in &taxis.terminals {
        let legs = route(&taxis.terminals, origin.id, t.id);
        let (kind, cost) = if t.id == origin.id {
            (TERMINAL_ORIGIN, 0)
        } else {
            match &legs {
                Some(legs) if taxis.open_to(origin.id, t) => {
                    (TERMINAL_CONNECTED, fare(&taxis.terminals, legs))
                }
                _ => (TERMINAL_DISCONNECTED, 0),
            }
        };
        let place = pad(t);
        thread.invoke(
            "addTaxiTerminalData",
            vec![
                Value::Number(taxis.ui_id(t.id)),
                Value::Number(f64::from(place.x)),
                Value::Number(f64::from(place.z)),
                Value::String(t.name.clone()),
                Value::Number(kind),
                Value::Number(cost as f64),
                Value::Number(0.0),
                Value::String(String::new()),
            ],
        );
        // The way there, terminal by terminal, for the window's route line:
        // none to a terminal the character cannot fly to yet.
        let line: Vec<Value> = legs
            .filter(|_| kind == TERMINAL_CONNECTED)
            .unwrap_or_default()
            .iter()
            .map(|id| Value::Number(taxis.ui_id(*id)))
            .collect();
        flash_hud::set_answer(
            &format!("getsTaxiRoute:{origin_ui}:{}", taxis.ui_id(t.id)),
            Value::List(line),
        );
    }
    for t in &taxis.terminals {
        for r in &t.routes {
            if taxis.by_id(r.to).is_some() {
                thread.invoke(
                    "addTaxiRouteData",
                    vec![
                        Value::Number(taxis.ui_id(t.id)),
                        Value::Number(taxis.ui_id(r.to)),
                    ],
                );
            }
        }
    }
    thread.invoke(
        "setOriginTerminalData",
        vec![Value::Number(origin_ui), Value::String(origin.name.clone())],
    );
    thread.invoke(
        "setPlayerMoney",
        vec![
            Value::String(credits_text(taxis.credits)),
            Value::Number(taxis.credits as f64),
        ],
    );
    thread.invoke("onChangedGuiTaxiEnabled", vec![Value::Bool(true)]);
    info!("taxis: window open at {}", origin.name);
    commands.insert_resource(TaxiWindow {
        origin: origin.id,
        held: taxis.held(),
    });
}

/// The flight under way: the curve the speeder follows (metres) with each
/// point's distance along it, how far along it is, where the player steps
/// off, and the speeder.
#[derive(Resource)]
pub(crate) struct TaxiRide {
    line: Vec<Vec3>,
    along: Vec<f32>,
    travelled: f32,
    landing: Vec3,
    to: String,
    /// The destination terminal's `tax.*` record.
    to_record: String,
    /// Where the speeder is, its heading (yaw about up, radians, 0 with its
    /// nose down +Z), nose up and bank, and the turn they make.
    at: Vec3,
    yaw: f32,
    pitch: f32,
    bank: f32,
    turn: Quat,
    /// The turn of one step of the game before, and the one that the picture has
    /// between the two.
    before: Quat,
    shown: Quat,
    started: bool,
    /// How far back the camera rides for this taxi, once its model is in.
    chase: f32,
    /// Which way the camera looks from there.
    look: Lookout,
    /// How far out the player had the camera before the ride.
    zoom_before: f32,
    /// Seconds of getting in left (unknown until the clip is loaded), and,
    /// once landed, of getting out.
    board: f32,
    alight: Option<f32>,
    /// The taxi: its model and its rider's clips.
    vehicle: swtor_world::taxi::Vehicle,
    /// How far the taxi is parked off its route's start.
    shift: Vec3,
    /// Where the rider's origin goes on the taxi, along its own axes.
    rider: Vec3,
    speeder: Option<Entity>,
    done: bool,
    /// Where the ride last put the player's feet.
    placed: Option<Vec3>,
    /// The player died or was moved away, so the ride is over ([`leave`]).
    broken: bool,
    /// The area and character the ride is in.
    held: (String, Option<u32>),
}

/// The taxi when a terminal's own is not in the game's tables: the air
/// speeder that leaves the Jedi Retreat's pad.
fn fallback_vehicle() -> swtor_world::taxi::Vehicle {
    swtor_world::taxi::Vehicle {
        name: "veh.taxi.speeder_air".into(),
        model: "/resources/art/dynamic/mag/model/mag_taxi_airspeeder_v01.gr2".into(),
        enter: Some("as_mount_landspeeder_enter_1".into()),
        ride: Some("as_mount_landspeeder_ride_idle".into()),
        exit: Some("as_mount_landspeeder_exit".into()),
        scale: 1.0,
        skeleton: Some("/resources/art/dynamic/spec/taxi_skeleton.gr2".into()),
        idle: Some("/resources/anim/placeable/taxi/idle.jba".into()),
        network: Some("/resources/anim/placeable/taxi/spacevehicle_idleonly.mph".into()),
    }
}

/// A scripted ride with nothing to see under its rider, such as a rope.
fn no_vehicle() -> swtor_world::taxi::Vehicle {
    swtor_world::taxi::Vehicle {
        name: String::new(),
        model: String::new(),
        enter: None,
        ride: None,
        exit: None,
        scale: 1.0,
        skeleton: None,
        idle: None,
        network: None,
    }
}

/// A route's own vehicle, a key of `spnVehicleProtoData`.
const TAX_VEHICLE: u64 = 0x4000_001c_c29b_7480;
/// The folder of the designers' marker models. The rappel ropes' vehicle is
/// one, and it is not meant to be seen.
const MARKER_MODELS: &str = "/designblockout/";

/// The vehicle a scripted route names.
fn scripted_vehicle(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    key: i64,
) -> Option<swtor_world::taxi::Vehicle> {
    let vehicles = catalog
        .fields_by_name(install, "spnVehicleProtoData")
        .ok()?;
    let looks = catalog
        .fields_by_name(install, "vehAppearanceProtoData")
        .ok()?;
    let mut vehicle = swtor_world::taxi::vehicle(install, &vehicles, &looks, key)?;
    if vehicle.model.contains(MARKER_MODELS) {
        vehicle.model.clear();
    }
    Some(vehicle)
}

/// The flight a script's two `tax.*` records name: the source's route to the
/// destination, along its area path and then its landing path. These records
/// have no map note, so the area's terminals do not hold them.
fn scripted_flight(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    paths: &[fmt_swtor::area::Path],
    from: &str,
    to: &str,
) -> Option<Flight> {
    use fmt_swtor::gom::fields::Value as Gom;
    use fmt_swtor::gom::known;
    let source = catalog.fields_by_name(install, from).ok()?;
    let to = catalog.id_by_name(install, to)?;
    let routes = known::TaxiRecord::from_fields(&source).routes;
    let index = routes.iter().position(|r| r.destination_id == Some(to))?;
    let route = &routes[index];
    // The landing path and the vehicle are on the route itself, or else on
    // the source terminal.
    let own = match swtor_world::catalog::field(&source, known::TAX_ROUTES) {
        Some(Gom::List(items)) => items
            .iter()
            .filter_map(|item| match item {
                Gom::Object(fields) => Some(fields.as_slice()),
                _ => None,
            })
            .nth(index)
            .unwrap_or_default(),
        _ => &[],
    };
    let value = |id: u64| {
        own.iter()
            .chain(&source.fields)
            .find(|f| f.id == id)
            .map(|f| &f.value)
    };
    let mut line = path_points(paths, route.path_fqn.as_deref()?, route.reversed)?;
    if let Some(Gom::Str(landing)) = value(known::TAX_ARRIVAL_POINT) {
        line.extend(every_point(paths, landing));
    }
    let vehicle = match value(TAX_VEHICLE) {
        Some(Gom::Int(key)) => scripted_vehicle(install, catalog, *key),
        _ => None,
    };
    Some(Flight {
        line,
        vehicle: vehicle.unwrap_or_else(no_vehicle),
    })
}

/// Starts the next ride a script asked for, when none is under way and the
/// player is there for it.
///
/// The game's data does not say what counts as boarding. Here the player
/// boards a held ride by standing near its start or by using a taxi pad, and
/// they stay on board when one held ride follows another.
fn start_scripted(
    commands: &mut Commands,
    taxis: &mut Taxis,
    game: &Game,
    paths: &[fmt_swtor::area::Path],
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    feet: Vec3,
) -> bool {
    let boarded = taxis.boarded;
    let Some(next) = taxis.waiting.front_mut() else {
        taxis.boarded = false;
        return false;
    };
    if next.flight.is_none() {
        next.flight = scripted_flight(install, catalog, paths, &next.from, &next.to);
    }
    let Some(flight) = next.flight.clone() else {
        warn!("taxis: no flight from {} to {}", next.from, next.to);
        taxis.waiting.pop_front();
        taxis.boarded &= taxis.waiting.iter().any(|w| w.held);
        return false;
    };
    let there = flight
        .line
        .first()
        .is_some_and(|start| start.distance(feet) < PAD_REACH * 2.0);
    if next.held && !boarded && !there {
        return false;
    }
    let to_record = next.to.clone();
    info!("taxis: scripted ride from {} to {to_record}", next.from);
    taxis.waiting.pop_front();
    taxis.boarded = taxis.waiting.front().is_some_and(|w| w.held);
    let mut line = vec![feet];
    line.extend(flight.line);
    start_ride(
        commands,
        taxis.held(),
        game.zoom_target,
        &line,
        String::new(),
        to_record,
        flight.vehicle,
    );
    true
}

/// How a taxi stands on its own origin, metres.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stance {
    /// Where its model goes. The idle clip holds the model off its origin:
    /// the air speeder's by 0.35 m up and 0.55 m back, which puts the seat
    /// under the rider's clip.
    model: Transform,
    /// Where the rider's own origin goes: the skeleton's rider bone when it
    /// has one (a thranta's neck), else the taxi's origin.
    rider: Vec3,
}

/// The bone a taxi's skeleton carries its rider on, when it has one.
const RIDER_BONE: &str = "character_attach";

/// The [`Stance`] of `vehicle`, from its skeleton held in its idle clip's
/// first frame. A model without a skeleton stands on its origin.
fn stance(install: &tor_vfs::Install, vehicle: &swtor_world::taxi::Vehicle) -> Stance {
    let size = Transform::from_scale(Vec3::splat(vehicle.scale));
    let plain = Stance {
        model: size,
        rider: Vec3::ZERO,
    };
    let read = |path: &Option<String>| install.read(path.as_deref()?)?.ok();
    let Some(skeleton) = read(&vehicle.skeleton).and_then(|b| fmt_swtor::gr2::read(&b).ok()) else {
        return plain;
    };
    let Some(mut clip) = read(&vehicle.idle).and_then(|b| fmt_swtor::jba::read(&b).ok()) else {
        return plain;
    };
    let names: Vec<&str> = skeleton.skeleton.iter().map(|b| b.name.as_str()).collect();
    // The clip does not name its bones; its network does, which is the
    // folder's own library or the one the taxi's spec names.
    let named = vehicle.idle.as_deref().and_then(|idle| {
        swtor_world::clips::network_names(install, idle).or_else(|| {
            let network = fmt_swtor::mph::read(&read(&vehicle.network)?).ok()?;
            network.bones_for("idle.jba").map(<[String]>::to_vec)
        })
    });
    let Some(named) = named else { return plain };
    let order: Vec<&str> = named.iter().map(String::as_str).collect();
    clip.name_bones(&order);
    let map = viewer::model::match_bones(&skeleton, &clip);
    let joints =
        viewer::model::joint_transforms(&viewer::model::pose_world(&skeleton, &clip, &map, 0.0));
    let binds = viewer::model::inverse_bindposes(&skeleton);
    let bone = |name: &str| names.iter().position(|n| *n == name);
    let model = bone("Root").map_or(Transform::IDENTITY, |i| {
        Transform::from_matrix(joints[i].to_matrix() * binds[i])
    });
    // A van's rider bone is above its roof, and it has no riding clip: its
    // passenger stays at the origin.
    let rider = bone(RIDER_BONE)
        .filter(|_| vehicle.ride.is_some())
        .map_or(Vec3::ZERO, |i| joints[i].translation);
    Stance {
        model: size * model,
        rider: rider * vehicle.scale,
    }
}

/// A clip name as the tables give it and as a body's folder may number it
/// (`as_mount_bike_ride_idle` is `as_mount_bike_ride_idle_1` on disk).
fn numbered(name: &str) -> Vec<String> {
    // The numbered files first: the bare name is matched loosely, and a
    // bike's `…_ride_idle` could find its `…_ride_idle_1_left`.
    let mut out = Vec::new();
    if !name.ends_with(|c: char| c.is_ascii_digit()) {
        out.extend((1..=3).map(|n| format!("{name}_{n}")));
    }
    out.push(name.to_string());
    out
}

/// How far the parked taxi eases back onto its route, metres: it parks
/// beside the player, where its getting-in clip has them stand.
const PARK_EASE: f32 = 10.0;
/// How far along the route the parked speeder looks to point its nose,
/// metres: the path's first point can sit right by the pad, any way round.
const AIM_AHEAD: f32 = 15.0;
/// How far ahead and behind the speeder looks along its curve for its
/// heading, metres, so one short bend does not jerk it round.
const LOOK: f32 = 4.0;
/// The most it noses up or down, and banks into a turn, radians.
const MOST_PITCH: f32 = 0.35;
const MOST_BANK: f32 = 0.45;
/// How much it banks per radian a second of turning.
const BANK_PER_TURN: f32 = 0.5;
/// How long it takes to reach full speed, seconds, and how far out from the
/// pad it starts slowing, metres.
const SPEED_UP: f32 = 2.0;
const SLOW_DOWN: f32 = 30.0;
/// How far back the camera rides: half again the taxi's length, and never
/// nearer than this, metres.
const CHASE_PER_LENGTH: f32 = 1.5;
const CHASE_LEAST: f32 = 6.0;

/// A smooth curve through `raw` (centripetal Catmull-Rom, which does not
/// loop or overshoot where short and long steps meet), a point every two
/// metres or so. Points closer than half a metre to the one before count
/// once.
fn smooth(raw: &[Vec3]) -> Vec<Vec3> {
    let mut pts: Vec<Vec3> = Vec::new();
    for &p in raw {
        if pts.last().is_none_or(|l| l.distance(p) > 0.5) {
            pts.push(p);
        }
    }
    if pts.len() < 3 {
        return pts;
    }
    let n = pts.len();
    // The ends carry on the way they were going.
    let at = |i: isize| -> Vec3 {
        if i < 0 {
            2.0 * pts[0] - pts[1]
        } else if i as usize >= n {
            2.0 * pts[n - 1] - pts[n - 2]
        } else {
            pts[i as usize]
        }
    };
    let mut out = vec![pts[0]];
    for i in 0..n - 1 {
        let i = i as isize;
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        let steps = ((p1.distance(p2) / 2.0).ceil() as usize).clamp(1, 128);
        for k in 1..=steps {
            out.push(centripetal(p0, p1, p2, p3, k as f32 / steps as f32));
        }
    }
    out
}

/// The point `f` of the way from `p1` to `p2` on the centripetal
/// Catmull-Rom curve through all four.
fn centripetal(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, f: f32) -> Vec3 {
    let gap = |a: Vec3, b: Vec3| a.distance(b).max(1e-3).sqrt();
    let t0 = 0.0;
    let t1 = t0 + gap(p0, p1);
    let t2 = t1 + gap(p1, p2);
    let t3 = t2 + gap(p2, p3);
    let u = t1 + (t2 - t1) * f;
    let mix = |a: Vec3, b: Vec3, ta: f32, tb: f32| {
        a * ((tb - u) / (tb - ta)) + b * ((u - ta) / (tb - ta))
    };
    let a1 = mix(p0, p1, t0, t1);
    let a2 = mix(p1, p2, t1, t2);
    let a3 = mix(p2, p3, t2, t3);
    let b1 = mix(a1, a2, t0, t2);
    let b2 = mix(a2, a3, t1, t3);
    mix(b1, b2, t1, t2)
}

/// Each point's distance along `line`.
fn distances(line: &[Vec3]) -> Vec<f32> {
    let mut d = 0.0;
    let mut out = Vec::with_capacity(line.len());
    for (i, p) in line.iter().enumerate() {
        if i > 0 {
            d += p.distance(line[i - 1]);
        }
        out.push(d);
    }
    out
}

/// The point `s` metres along `line`, held at its ends.
fn point_at(line: &[Vec3], along: &[f32], s: f32) -> Vec3 {
    let Some(&last) = line.last() else {
        return Vec3::ZERO;
    };
    let i = along.partition_point(|&d| d <= s);
    if i == 0 {
        return line[0];
    }
    if i >= line.len() {
        return last;
    }
    let (a, b) = (along[i - 1], along[i]);
    let f = if b > a { (s - a) / (b - a) } else { 0.0 };
    line[i - 1].lerp(line[i], f)
}

/// An angle brought into -π..π, the short way round.
fn wrap(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (a + PI).rem_euclid(TAU) - PI
}

/// An area path by name, in metres, the right way round.
fn path_points(paths: &[fmt_swtor::area::Path], name: &str, reversed: bool) -> Option<Vec<Vec3>> {
    let name = name.to_ascii_lowercase();
    let p = paths.iter().find(|p| p.fqn.to_ascii_lowercase() == name)?;
    let mut pts: Vec<Vec3> = p
        .points
        .iter()
        .map(|pt| Vec3::from(pt.position) * swtor_world::spawners::GR2_TO_METRES)
        .collect();
    if reversed {
        pts.reverse();
    }
    (pts.len() >= 2).then_some(pts)
}

/// Every point of an area path by name, in metres. A landing path can be a
/// single point.
fn every_point(paths: &[fmt_swtor::area::Path], name: &str) -> Vec<Vec3> {
    paths
        .iter()
        .find(|p| p.fqn.eq_ignore_ascii_case(name))
        .into_iter()
        .flat_map(|p| p.points.iter())
        .map(|pt| Vec3::from(pt.position) * swtor_world::spawners::GR2_TO_METRES)
        .collect()
}

/// How long a refusal stays on screen, in seconds.
const NOTICE_SECONDS: f32 = 3.0;

/// A refusal shown across the top of the screen, as the game shows its
/// errors, until it fades.
#[derive(Resource)]
pub(crate) struct Notice {
    text: String,
    left: f32,
}

/// The text node a [`Notice`] is drawn in.
#[derive(Component)]
pub(crate) struct NoticeText;

/// A flight the window cannot make: on screen and in chat.
fn refuse(commands: &mut Commands, game: &mut Game, overlay: Option<&Overlay>, line: &str) {
    commands.insert_resource(Notice {
        text: line.to_string(),
        left: NOTICE_SECONDS,
    });
    if let Some(o) = overlay {
        o.thread.invoke(
            "addChatMessage",
            vec![
                Value::Number(0.0),
                Value::Number(f64::from(0xFF4444_u32)),
                Value::String(line.to_string()),
            ],
        );
    }
    game.log.push(line.to_string());
}

/// Whether the player is dead.
fn player_down(game: &Game) -> bool {
    game.defeat.is_some()
        || game
            .world
            .unit(sim::demo::PLAYER)
            .is_some_and(|me| !me.alive())
}

/// Whether a ride a script asked for can start now.
fn can_leave(game: &Game) -> bool {
    game.talk.is_none() && !player_down(game)
}

/// How far something else has to move the player from where the ride put
/// them to end it, in metres. Gravity and the ground move them less between
/// two ticks.
const MOVED_AWAY: f32 = 5.0;

/// Whether the ride is over before it lands. `feet` is where the player
/// stands before the ride places them again.
fn breaks_ride(down: bool, landed: bool, placed: Option<Vec3>, feet: Option<Vec3>) -> bool {
    down || (!landed
        && placed
            .zip(feet)
            .is_some_and(|(placed, feet)| placed.distance(feet) > MOVED_AWAY))
}

/// Acts on the window: a clicked terminal is paid for and flown to; a
/// closed window goes. A ride a script asked for starts here too.
#[allow(clippy::too_many_arguments)]
pub(crate) fn choose(
    mut commands: Commands,
    mut taxis: ResMut<Taxis>,
    mut game: ResMut<Game>,
    mut overlay: Option<ResMut<Overlay>>,
    window: Option<Res<TaxiWindow>>,
    area: Option<Res<viewer::AreaPlay>>,
    walk: Option<Res<viewer::Walk>>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    ride: Option<Res<TaxiRide>>,
) {
    travel_requests::set_on_taxi(ride.is_some());
    taxis.line_up(travel_requests::take_rides());
    let feet = walk.as_deref().and_then(|w| w.feet(&game.world));
    let picked = PICKED.lock().ok().and_then(|mut p| p.take());
    let closed = CLOSED
        .lock()
        .map(|mut c| std::mem::take(&mut *c))
        .unwrap_or(false);
    let shut = |commands: &mut Commands, overlay: &mut Option<ResMut<Overlay>>| {
        if let Some(o) = overlay.as_deref_mut() {
            o.thread
                .invoke("onChangedGuiTaxiEnabled", vec![Value::Bool(false)]);
            crate::flash::redraw_maps(o);
        }
        commands.remove_resource::<TaxiWindow>();
    };
    // A scripted ride waits while the player is dead or in a conversation.
    if ride.is_none()
        && can_leave(&game)
        && !taxis.waiting.is_empty()
        && let (Some(area), Some(install), Some(catalog), Some(feet)) =
            (area.as_deref(), install, catalog, feet)
        && start_scripted(
            &mut commands,
            &mut taxis,
            &game,
            &area.area.paths,
            &install.0,
            &catalog.0,
            feet,
        )
    {
        if window.is_some() {
            shut(&mut commands, &mut overlay);
        }
        return;
    }
    // The HUD's credits are this character's, once the HUD has drawn its
    // own starting amount.
    if !taxis.money_shown
        && let Some(o) = overlay.as_deref()
        && o.inventory_init_sent
    {
        o.thread.invoke(
            "setPlayerMoney",
            vec![
                Value::String(credits_text(taxis.credits)),
                Value::Number(taxis.credits as f64),
            ],
        );
        taxis.money_shown = true;
    }
    let Some(window) = window else { return };
    // Nobody picks another flight during a ride or while dead, so nothing is
    // charged.
    if ride.is_some() || player_down(&game) || (closed && picked.is_none()) {
        shut(&mut commands, &mut overlay);
        return;
    }
    // The terminal the player stands at goes nowhere.
    let Some(picked) = picked.filter(|p| f64::from(*p) != taxis.ui_id(window.origin)) else {
        return;
    };
    let Some(to) = taxis
        .terminals
        .get(picked.saturating_sub(1) as usize)
        .cloned()
    else {
        return;
    };
    let Some(legs) =
        route(&taxis.terminals, window.origin, to.id).filter(|_| taxis.open_to(window.origin, &to))
    else {
        let line = if taxis.locked.contains(&to.record) {
            "That taxi terminal is closed to you."
        } else if taxis.open_to(window.origin, &to) {
            "This taxi does not connect to this destination."
        } else {
            "You have not discovered that taxi terminal yet."
        };
        refuse(&mut commands, &mut game, overlay.as_deref(), line);
        return;
    };
    let cost = fare(&taxis.terminals, &legs);
    if cost > taxis.credits {
        refuse(
            &mut commands,
            &mut game,
            overlay.as_deref(),
            "Insufficient Credits",
        );
        return;
    }
    taxis.credits -= cost;
    taxis.keep_credits();
    if let Some(o) = overlay.as_deref() {
        o.thread.invoke(
            "setPlayerMoney",
            vec![
                Value::String(credits_text(taxis.credits)),
                Value::Number(taxis.credits as f64),
            ],
        );
    }
    shut(&mut commands, &mut overlay);
    // The flight: each leg's own path, the right way round; a leg with no
    // path flies straight.
    let paths = area
        .as_deref()
        .map(|a| a.area.paths.as_slice())
        .unwrap_or_default();
    let mut line: Vec<Vec3> = feet.into_iter().collect();
    for pair in legs.windows(2) {
        let (Some(a), Some(b)) = (taxis.by_id(pair[0]), taxis.by_id(pair[1])) else {
            continue;
        };
        let leg = a.routes.iter().find(|r| r.to == b.id);
        let along = leg.and_then(|r| path_points(paths, r.path.as_deref()?, r.reversed));
        match along {
            Some(pts) => line.extend(pts),
            None => line.extend([pad(a) + Vec3::Y * 8.0, pad(b) + Vec3::Y * 8.0]),
        }
    }
    // The terminal's own landing path brings the speeder down at its pad;
    // the passenger steps off where it ends.
    if let Some(pts) = to
        .arrival
        .as_deref()
        .and_then(|a| path_points(paths, a, false))
    {
        line.extend(pts);
    }
    let landing = line
        .last()
        .copied()
        .filter(|l| l.distance(pad(&to)) < 40.0)
        .unwrap_or(pad(&to));
    line.push(landing);
    game.log
        .push(format!("Taking a taxi to {} ({cost} credits)", to.name));
    info!(
        "taxis: flying {} leg(s), {} point(s), to {}",
        legs.len() - 1,
        line.len(),
        to.name
    );
    // The taxi is the one that leaves from here.
    let vehicle = taxis
        .by_id(window.origin)
        .and_then(|t| t.vehicle.clone())
        .unwrap_or_else(fallback_vehicle);
    info!("taxis: the taxi is {} ({})", vehicle.name, vehicle.model);
    start_ride(
        &mut commands,
        taxis.held(),
        game.zoom_target,
        &line,
        to.name.clone(),
        to.record.clone(),
        vehicle,
    );
}

/// Starts a ride along `line`, from the player's feet to where they step
/// off. `to` is the destination's name, empty when it has none.
fn start_ride(
    commands: &mut Commands,
    held: (String, Option<u32>),
    zoom_before: f32,
    line: &[Vec3],
    to: String,
    to_record: String,
    vehicle: swtor_world::taxi::Vehicle,
) {
    let landing = line.last().copied().unwrap_or(Vec3::ZERO);
    // The taxi points where it flies first.
    let mut yaw = 0.0;
    if let Some(&feet) = line.first() {
        let ahead = line
            .iter()
            .find(|p| Vec2::new(p.x - feet.x, p.z - feet.z).length() > AIM_AHEAD)
            .or(line.last())
            .copied()
            .unwrap_or(feet);
        let first = ahead - feet;
        if first.x.abs() + first.z.abs() > 1e-3 {
            yaw = first.x.atan2(first.z);
        }
    }
    // The game's paths are marked smooth: the speeder flies a curve through
    // their points, not the corners between them. (Their points' own turns
    // are not used: they hold no bank, and many are left at zero.)
    let line = smooth(line);
    let along = distances(&line);
    let start = line.first().copied().unwrap_or(landing);
    commands.insert_resource(TaxiRide {
        held,
        line,
        along,
        travelled: 0.0,
        landing,
        to,
        to_record,
        at: start,
        yaw,
        pitch: 0.0,
        bank: 0.0,
        turn: Quat::IDENTITY,
        before: Quat::IDENTITY,
        shown: Quat::IDENTITY,
        started: false,
        chase: 0.0,
        look: Lookout::default(),
        zoom_before,
        board: f32::INFINITY,
        alight: None,
        vehicle,
        shift: Vec3::ZERO,
        rider: Vec3::ZERO,
        speeder: None,
        done: false,
        placed: None,
        broken: false,
    });
}

/// `10000` as the HUD writes credits: `10,000`.
pub(crate) fn credits_text(n: i64) -> String {
    let digits = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// Where the camera looks during a ride. It comes round behind the taxi and
/// turns with it. Once the player turns it, by mouse or by stick, it stays that
/// far round and still turns with the taxi.
#[derive(Default)]
struct Lookout {
    /// How far the player has it turned from behind the taxi.
    turned: f32,
    /// The yaw that the ride gave the camera last.
    last: Option<f32>,
    /// What the first person view takes for ahead. It goes after the way that the
    /// taxi faces, `quick` times a second.
    ahead: Option<f32>,
    quick: f32,
    /// How far it was from the way that the taxi faces in the picture before.
    off: f32,
    /// How much of the taxi's climb the first person view has taken on.
    climbs: f32,
}

/// How far to each side a passenger can look, in radians: 120 degrees. The neck
/// and the shoulders of a person who sits turn no further.
const MOST_LOOK: f32 = 2.094;

/// How quickly the first person view turns to the way that the taxi faces while
/// the passenger gets in, and how quickly it turns with the taxi on the way.
const LOOK_AHEAD: f32 = 2.5;
const LOOK_ALONG: f32 = 8.0;

impl Lookout {
    /// The camera's next yaw, for a taxi that faces `facing`. `held` is while
    /// the player holds the camera with the mouse.
    fn follow(&mut self, yaw: f32, facing: f32, held: bool, dt: f32) -> f32 {
        let moved = self.last.is_some_and(|last| wrap(yaw - last).abs() > 1e-4);
        if held || moved {
            self.turned = wrap(yaw - facing);
        }
        let k = 1.0 - (-2.5 * dt).exp();
        let next = yaw + wrap(facing + self.turned - yaw) * k;
        self.last = Some(next);
        self.ahead = None;
        next
    }

    /// The next yaw of the first person view, for a taxi that faces `facing`. It
    /// turns with the taxi, so the passenger looks where the taxi goes. What the
    /// player turns it by stays, as far as a passenger can turn their head.
    fn ride_along(&mut self, yaw: f32, facing: f32, boarding: bool, dt: f32) -> f32 {
        let by_player = self.last.map_or(0.0, |last| wrap(yaw - last));
        let mut ahead = self.ahead.unwrap_or_else(|| {
            self.quick = 0.0;
            self.off = wrap(yaw - facing).abs();
            yaw - by_player - self.turned
        });
        self.turned = (self.turned + by_player).clamp(-MOST_LOOK, MOST_LOOK);
        let quick = if boarding { LOOK_AHEAD } else { LOOK_ALONG };
        self.quick += (quick - self.quick) * (1.0 - (-3.0 * dt).exp());
        ahead += wrap(facing - ahead) * (1.0 - (-self.quick * dt).exp());
        self.ahead = Some(ahead);
        // At the start the passenger can look further round than that.
        let most = MOST_LOOK.max(self.off);
        let off = wrap(ahead + self.turned - facing).clamp(-most, most);
        self.off = off.abs();
        let next = facing + off;
        self.last = Some(next);
        next
    }

    /// How much further up the first person view looks now, for a taxi that climbs
    /// by `pitch`.
    fn climb(&mut self, pitch: f32, dt: f32) -> f32 {
        let more = (pitch - self.climbs) * (1.0 - (-4.0 * dt).exp());
        self.climbs += more;
        more
    }
}

/// Flies the player along the ride's line after the sim has moved them, so
/// nothing of the walk (gravity, the floor) holds them; lands them on the
/// destination's pad.
pub(crate) fn fly(
    ride: Option<ResMut<TaxiRide>>,
    mut game: ResMut<Game>,
    walk: Option<ResMut<viewer::Walk>>,
    time: Res<Time>,
) {
    let (Some(mut ride), Some(mut walk)) = (ride, walk) else {
        return;
    };
    if ride.broken {
        return;
    }
    let stands = walk.feet(&game.world);
    if breaks_ride(player_down(&game), ride.done, ride.placed, stands) {
        ride.broken = true;
        return;
    }
    game.movement = (0.0, 0.0);
    if ride.done {
        return;
    }
    let dt = time.delta_secs();
    let total = ride.along.last().copied().unwrap_or(0.0);
    // It eases off the pad and slows onto the next one.
    let off = (ride.travelled / (SPEED * SPEED_UP)).sqrt();
    let on = (total - ride.travelled) / SLOW_DOWN;
    let speed = SPEED * off.min(on).clamp(0.15, 1.0);
    // It waits on the pad while the passenger gets in.
    let boarding = ride.board > 0.0;
    if boarding {
        ride.board -= dt;
    } else {
        ride.travelled += speed * dt;
    }
    let done = ride.travelled >= total;
    let s = ride.travelled.min(total);
    let here = if done {
        ride.landing
    } else {
        point_at(&ride.line, &ride.along, s) + ride.shift * (1.0 - s / PARK_EASE).clamp(0.0, 1.0)
    };
    // Its heading is the curve's, a little ahead and behind; its nose is
    // the model's +Z (the windscreen's end).
    let ahead =
        point_at(&ride.line, &ride.along, s + LOOK) - point_at(&ride.line, &ride.along, s - LOOK);
    let flat = Vec2::new(ahead.x, ahead.z);
    if flat.length() > 0.2 && !boarding {
        let want = flat.x.atan2(flat.y);
        let pitch = (ahead.y / ahead.length())
            .asin()
            .clamp(-MOST_PITCH, MOST_PITCH);
        // Turning eases in, and it leans into the turn as hard as it turns.
        let k = 1.0 - (-4.0 * dt).exp();
        let before = ride.yaw;
        ride.yaw += wrap(want - ride.yaw) * k;
        let rate = if dt > 0.0 {
            wrap(ride.yaw - before) / dt
        } else {
            0.0
        };
        let bank = (-rate * BANK_PER_TURN).clamp(-MOST_BANK, MOST_BANK);
        ride.bank += (bank - ride.bank) * (1.0 - (-3.0 * dt).exp());
        ride.pitch += (pitch - ride.pitch) * k;
    }
    if !ride.started && ride.chase > 0.0 {
        // The camera pulls back to see the whole taxi.
        game.zoom_target = game.zoom_target.max(ride.chase);
        ride.started = true;
    }
    if done {
        ride.pitch = 0.0;
        ride.bank = 0.0;
        game.zoom_target = ride.zoom_before;
    }
    ride.before = ride.turn;
    // Nose up is a turn of -pitch about its side; a bank to its left (the
    // way it turns when its heading grows) is a turn of -bank about its nose.
    ride.turn = Quat::from_rotation_y(ride.yaw)
        * Quat::from_rotation_x(-ride.pitch)
        * Quat::from_rotation_z(-ride.bank);
    ride.at = here;
    // The sim's player goes with the speeder's origin; `lean` seats them.
    let feet = here;
    ride.placed = Some(feet);
    walk.motion = viewer::collision::Motion {
        feet: viewer::bevy_to_area(feet),
        ..Default::default()
    };
    // The sim's facing is a bearing in its own ground plane (x, -z): the
    // way the nose points.
    let nose = Vec3::new(ride.yaw.sin(), 0.0, ride.yaw.cos());
    game.facing = nose.x.atan2(-nose.z).rem_euclid(std::f32::consts::TAU);
    game.body_yaw = game.facing;
    game.loco_bearing = 0.0;
    // The first person view turns in every picture, and not in every step of the
    // game (see `seat`).
    if !game.rig.in_head() {
        game.rig.yaw = ride
            .look
            .follow(game.rig.yaw, game.facing, game.orbit, dt)
            .rem_euclid(std::f32::consts::TAU);
    }
    if let Some(me) = game
        .world
        .units
        .iter_mut()
        .find(|u| u.id == sim::demo::PLAYER)
    {
        me.position[0] = (feet.x * 100.0).round() as i32;
        me.position[1] = (-feet.z * 100.0).round() as i32;
        me.position[2] = (feet.y * 100.0).round() as i32;
    }
    if done {
        if ride.to.is_empty() {
            info!("taxis: arrived at {}", ride.to_record);
        } else {
            let line = format!("Arrived at {}", ride.to);
            info!("taxis: {line}");
            game.log.push(line);
        }
        if let Ok(mut a) = ARRIVED.lock() {
            *a = Some(ride.to_record.clone());
        }
        ride.done = true;
    }
}

/// Puts the speeder under the passenger and sits them in it when a ride
/// starts, moves it with the ride, and takes both away when it lands.
#[allow(clippy::too_many_arguments)]
pub(crate) fn speeder(
    mut commands: Commands,
    ride: Option<ResMut<TaxiRide>>,
    (game, walk): (Res<Game>, Option<Res<viewer::Walk>>),
    area: Option<ResMut<viewer::AreaMaterials>>,
    mut builder: Option<ResMut<viewer_bodies::TestBodyBuilder>>,
    mut gestures: ResMut<viewer_bodies::GestureCache>,
    mut bodies: Query<(&viewer_bodies::Body, &mut viewer_bodies::SkinnedBody)>,
    mut places: Query<&mut Transform>,
    (time, steps): (Res<Time>, Res<Time<Fixed>>),
    (mut meshes, mut materials, mut images): (
        ResMut<Assets<Mesh>>,
        ResMut<Assets<StandardMaterial>>,
        ResMut<Assets<Image>>,
    ),
) {
    let Some(mut ride) = ride.filter(|r| !r.broken) else {
        return;
    };
    ride.shown = ride.before.slerp(ride.turn, steps.overstep_fraction());
    let player = bodies
        .iter_mut()
        .find(|(b, _)| b.0 == sim::demo::PLAYER)
        .map(|(_, s)| s);
    let mut player = player;
    let install = area.as_deref().map(|a| a.install.clone());
    let mut load = |body: &viewer_bodies::SkinnedBody, name: &str| {
        let install = install.as_ref()?;
        let mut local = None;
        let names = builder
            .as_deref_mut()
            .map(|b| &mut b.clip_names)
            .unwrap_or(&mut local);
        viewer_bodies::load_gesture_clip(
            &mut gestures,
            install,
            names,
            &body.set.folder,
            &body.set.skeleton,
            name,
        )
    };
    if ride.done {
        match ride.alight {
            // Landed: the passenger gets out, then the speeder goes.
            None => {
                let mut left = 0.0;
                let exit = ride.vehicle.exit.clone();
                if let (Some(body), Some(exit)) = (player.as_deref_mut(), exit) {
                    let alight = load(body, &exit);
                    info!(
                        "taxis: getting out with {exit}: {}",
                        if alight.is_some() {
                            "loaded"
                        } else {
                            "missing"
                        }
                    );
                    // The riding posture stays under the clip until it
                    // ends: without one, the movement driver would stand
                    // the passenger up over it.
                    if let Some((clip, map)) = alight {
                        left = clip.length;
                        body.cutscene_anim
                            .play(viewer_bodies::ActiveGesture::new(clip, map, 0.0, false));
                    }
                }
                ride.alight = Some(left);
            }
            Some(left) if left > 0.0 => ride.alight = Some(left - time.delta_secs()),
            Some(_) => {
                if let Some(body) = player.as_deref_mut() {
                    body.cutscene_anim.clear_posture();
                }
                if let Some(e) = ride.speeder.take() {
                    commands.entity(e).despawn();
                }
                commands.remove_resource::<TaxiRide>();
                info!("taxis: passenger off, speeder gone");
            }
        }
        return;
    }
    let turn = ride.shown;
    // The passenger goes with it, and the picture shows both for the same
    // moment.
    let passenger = walk.and_then(|walk| walk.seen_feet(&game.world));
    let model_at = passenger
        .filter(|feet| feet.distance(ride.at) < 2.0)
        .unwrap_or(ride.at);
    if let Some(e) = ride.speeder {
        if let Ok(mut t) = places.get_mut(e) {
            t.translation = model_at;
            t.rotation = turn;
        }
        return;
    }
    let Some(mut area) = area else {
        warn!("taxis: no area materials for the speeder");
        ride.board = 0.0;
        return;
    };
    let area = &mut *area;
    let install = area.install.clone();
    let root = commands
        .spawn((
            // The model's meshes come in metres already.
            Transform::from_translation(model_at).with_rotation(turn),
            Visibility::default(),
        ))
        .id();
    let model = install
        .read(&ride.vehicle.model)
        .and_then(Result::ok)
        .and_then(|bytes| fmt_swtor::gr2::read(&bytes).ok());
    let stance = stance(&install, &ride.vehicle);
    ride.rider = stance.rider;
    if model.is_none() && !ride.vehicle.model.is_empty() {
        warn!("taxis: {} did not read", ride.vehicle.model);
    }
    if let Some(model) = model {
        let length = (model.bounds.max[2] - model.bounds.min[2])
            * swtor_world::spawners::GR2_TO_METRES
            * ride.vehicle.scale;
        ride.chase = (length * CHASE_PER_LENGTH).max(CHASE_LEAST);
        // The finest level of detail, each piece in its own material (as
        // the area's props are drawn, so the glass keeps its glow).
        for part in viewer::model::submeshes(&model)
            .into_iter()
            .filter(|p| p.lod.is_none_or(|(level, _)| level == 0))
        {
            let name = part.material.unwrap_or(part.name);
            let mesh = part.mesh;
            let material = area
                .library
                .named(&install, &name, &mut materials, &mut images)
                .unwrap_or_else(|| {
                    warn!("taxis: no material {name}");
                    materials.add(StandardMaterial::default())
                });
            commands.spawn((
                Mesh3d(meshes.add(mesh)),
                MeshMaterial3d(material),
                stance.model,
                ChildOf(root),
            ));
        }
    }
    ride.speeder = Some(root);
    info!(
        "taxis: speeder up, passenger {}",
        if player.is_some() {
            "seated"
        } else {
            "not found"
        }
    );
    // The passenger gets in, if the taxi has a clip for it, then rides.
    let mut board = 0.0;
    if let Some(body) = player.as_deref_mut() {
        let folder = body.set.folder.clone();
        let ride_clip = ride
            .vehicle
            .ride
            .as_deref()
            .map(numbered)
            .unwrap_or_default();
        match ride_clip
            .iter()
            .find_map(|c| load(body, c).map(|hit| (c.clone(), hit)))
        {
            Some((name, (clip, map))) => {
                info!("taxis: passenger rides with {folder}/{name}");
                body.cutscene_anim
                    .set_posture(clip, map, true, &Default::default());
            }
            None if ride.vehicle.ride.is_none() => {}
            None => warn!("taxis: no riding clip for {folder}"),
        }
        let enter = ride.vehicle.enter.clone();
        if let Some((clip, map)) = enter.as_deref().and_then(|e| load(body, e)) {
            info!(
                "taxis: getting in with {folder}/{}",
                enter.unwrap_or_default()
            );
            // The taxi parks so the player stands where the clip starts
            // them: its root's first place, in centimetres, across (x, to
            // the taxi's left) and back from its nose (y) from its origin.
            if let Some(root) = clip
                .bones
                .iter()
                .position(|b| b.name.as_deref() == Some("Root"))
            {
                let t = clip.pose_at(0.0)[root].1;
                let from = Vec3::new(t.x, 0.0, -t.y) / 100.0;
                ride.shift = -(Quat::from_rotation_y(ride.yaw) * from);
            }
            board = clip.length;
            let mut getting_in = viewer_bodies::ActiveGesture::new(clip, map, 0.0, false);
            getting_in.weight = 1.0;
            body.cutscene_anim.play(getting_in);
        }
    }
    ride.board = board;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_person_view_stays_with_the_passenger() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.insert_resource(crate::config::new_game(false));
        world.init_resource::<viewer_bodies::own_body::OwnSeat>();
        world.init_resource::<Time>();
        // Where the camera of the first person view is.
        let camera = |world: &mut World| {
            world.run_system_once(seat).unwrap();
            let rig = &world.resource::<Game>().rig;
            let seat = world.resource::<viewer_bodies::own_body::OwnSeat>().0;
            assert_eq!(rig.sits, seat.is_some());
            match (seat.map(|seat| seat.moves), rig.stays_out) {
                (None, false) => "on foot",
                (None, true) => "outside",
                (Some(true), false) => "with the passenger",
                (Some(false), false) => "in the seat",
                (Some(_), true) => unreachable!("in the seat and outside"),
            }
        };
        assert_eq!(camera(&mut world), "on foot");
        start_ride(
            &mut world.commands(),
            (String::new(), None),
            6.5,
            &[Vec3::ZERO, Vec3::X * 50.0],
            String::new(),
            String::new(),
            fallback_vehicle(),
        );
        world.flush();
        assert_eq!(camera(&mut world), "on foot", "the taxi is not there yet");
        let mut change = |with: fn(&mut TaxiRide)| {
            with(&mut world.resource_mut::<TaxiRide>());
            camera(&mut world)
        };
        let gets_in = change(|ride| {
            ride.speeder = Some(Entity::PLACEHOLDER);
            ride.board = 1.5;
        });
        assert_eq!(gets_in, "with the passenger");
        assert_eq!(change(|ride| ride.board = 0.0), "in the seat");
        assert_eq!(change(|ride| ride.done = true), "with the passenger");
        let van = change(|ride| {
            ride.done = false;
            ride.vehicle.ride = None;
        });
        assert_eq!(van, "outside", "a van has no seat");
        world.remove_resource::<TaxiRide>();
        assert_eq!(camera(&mut world), "on foot");
    }

    #[test]
    fn the_first_person_view_looks_where_the_taxi_goes() {
        const PICTURE: f32 = 1.0 / 60.0;
        let mut look = Lookout::default();
        // The character looks far to the side while they get in, and the stick
        // moves a little by itself.
        let (mut yaw, mut facing) = (2.8_f32, 0.0_f32);
        let mut picture = |look: &mut Lookout, by_player: f32, facing: f32, boarding: bool| {
            let next = look.ride_along(yaw + by_player, facing, boarding, PICTURE);
            let turned = wrap(next - yaw) / PICTURE;
            yaw = next;
            (wrap(next - facing), turned)
        };
        let mut off = 0.0;
        for _ in 0..150 {
            let (now, turned) = picture(&mut look, 0.0002, facing, true);
            assert!(turned.abs() < 4.0, "the view jerks round: {turned}");
            off = now;
        }
        assert!(off.abs() < 0.1, "{off}");
        // A sharp turn. The taxi goes round by 90 degrees in half a second.
        for i in 0..90 {
            facing += if i < 30 { 3f32.to_radians() } else { 0.0 };
            let (now, turned) = picture(&mut look, 0.0, facing, false);
            assert!(now.abs() < 0.6, "the view stays behind: {now}");
            assert!(turned.abs() < 4.0, "{turned}");
            off = now;
        }
        assert!(off.abs() < 0.1, "{off}");
        // The player looks to the side, and the view stays there in the next turn.
        for i in 0..120 {
            let by_player = if i < 30 { 1.2 / 30.0 } else { 0.0 };
            facing -= if i > 60 { 0.02 } else { 0.0 };
            off = picture(&mut look, by_player, facing, false).0;
        }
        assert!((off - 1.2).abs() < 0.25, "{off}");
        // Nobody can look straight back.
        for _ in 0..60 {
            off = picture(&mut look, 0.1, facing, false).0;
            assert!(off <= MOST_LOOK + 1e-3, "{off}");
        }
        assert!(off > MOST_LOOK - 0.1, "{off}");
        // The view goes up with the taxi, and comes back when it is level again.
        let up: f32 = (0..120).map(|_| look.climb(0.3, PICTURE)).sum();
        assert!((up - 0.3).abs() < 0.01, "{up}");
        let down: f32 = (0..120).map(|_| look.climb(0.0, PICTURE)).sum();
        assert!((up + down).abs() < 0.01, "{down}");
    }

    /// Every taxi of the areas in `TAXI_AREAS` with a skeleton and a riding
    /// clip has its rider's pelvis just over its seat, on six body types.
    #[test]
    #[ignore = "reads the installed game"]
    fn every_taxi_seats_its_rider() {
        let install = tor_vfs::Install::open(&tor_vfs::Install::find().unwrap()).unwrap();
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let mut vehicles: Vec<swtor_world::taxi::Vehicle> = Vec::new();
        let areas = std::env::var("TAXI_AREAS").expect("TAXI_AREAS: area ids, by spaces");
        for area in areas.split_whitespace() {
            for t in swtor_world::taxi::terminals(&install, &catalog, area) {
                if let Some(v) = t.vehicle
                    && !vehicles.contains(&v)
                {
                    vehicles.push(v);
                }
            }
        }
        assert!(!vehicles.is_empty());
        let mut names = None;
        let mut gestures = viewer_bodies::GestureCache::default();
        for v in vehicles {
            let stance = stance(&install, &v);
            println!(
                "{} x{} {:?} rider at {}",
                v.name, v.scale, stance.model, stance.rider
            );
            let model = fmt_swtor::gr2::read(&install.read(&v.model).unwrap().unwrap()).unwrap();
            let mut faces: Vec<[Vec3; 3]> = Vec::new();
            for part in viewer::model::submeshes(&model)
                .into_iter()
                .filter(|p| p.lod.is_none_or(|(level, _)| level == 0))
            {
                let Some(bevy::mesh::VertexAttributeValues::Float32x3(at)) =
                    part.mesh.attribute(Mesh::ATTRIBUTE_POSITION)
                else {
                    panic!("no positions");
                };
                let at: Vec<Vec3> = at
                    .iter()
                    .map(|p| stance.model.transform_point(Vec3::from(*p)))
                    .collect();
                let order: Vec<usize> = part.mesh.indices().unwrap().iter().collect();
                faces.extend(
                    order
                        .chunks_exact(3)
                        .map(|f| [at[f[0]], at[f[1]], at[f[2]]]),
                );
            }
            let Some(ride) = v.ride.as_deref() else {
                continue;
            };
            for body in ["bmn", "bfn", "bms", "bmf", "bma", "bfb"] {
                let set = viewer_bodies::cached_body_set(&install, body).unwrap();
                let (clip, map) = numbered(ride)
                    .iter()
                    .find_map(|c| {
                        viewer_bodies::load_gesture_clip(
                            &mut gestures,
                            &install,
                            &mut names,
                            &set.folder,
                            &set.skeleton,
                            c,
                        )
                    })
                    .unwrap_or_else(|| panic!("{body} has no {ride}"));
                let joints = viewer::model::joint_transforms(&viewer::model::pose_world(
                    &set.skeleton,
                    &clip,
                    &map,
                    0.0,
                ));
                let bone = |n: &str| {
                    let i = set
                        .skeleton
                        .skeleton
                        .iter()
                        .position(|b| b.name == n)
                        .unwrap();
                    joints[i].translation + stance.rider
                };
                let pelvis = bone("Pelvis");
                let under = faces
                    .iter()
                    .filter_map(|[a, b, c]| {
                        let d = (b.z - c.z) * (a.x - c.x) + (c.x - b.x) * (a.z - c.z);
                        let (x, z) = (pelvis.x - c.x, pelvis.z - c.z);
                        let u = ((b.z - c.z) * x + (c.x - b.x) * z) / d;
                        let v = ((c.z - a.z) * x + (a.x - c.x) * z) / d;
                        let w = 1.0 - u - v;
                        (d.abs() > 1e-9 && u >= 0.0 && v >= 0.0 && w >= 0.0)
                            .then_some(u * a.y + v * b.y + w * c.y)
                    })
                    .map(|y| pelvis.y - y)
                    .collect::<Vec<f32>>();
                let gap = under
                    .iter()
                    .copied()
                    .filter(|g| *g > -0.15)
                    .fold(f32::MAX, f32::min);
                let cover = under.iter().copied().filter(|g| *g <= -0.15).count();
                if v.skeleton.is_some() {
                    assert!(
                        (-0.1..0.3).contains(&gap) && cover == 0,
                        "{} {body}: {gap}",
                        v.name
                    );
                }
                println!(
                    "  {body} {ride}: pelvis {pelvis} toe {} | {gap:.2} m over the surface, {cover} surfaces above",
                    bone("LeftToe")
                );
            }
        }
    }

    #[test]
    fn the_curve_passes_its_points_without_overshooting() {
        // A short step then a long one, where a plain Catmull-Rom swings
        // wide; this one bows out a few metres round a corner at most.
        let raw = [
            Vec3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 60.0),
            Vec3::new(61.0, 0.0, 60.0),
        ];
        let line = smooth(&raw);
        for p in &raw {
            assert!(line.iter().any(|q| q.distance(*p) < 1e-3), "misses {p}");
        }
        for q in &line {
            assert!(
                q.x > -8.0 && q.x < 68.0 && q.z > -8.0 && q.z < 68.0,
                "overshoots at {q}"
            );
        }
        let along = distances(&line);
        assert_eq!(point_at(&line, &along, -5.0), line[0]);
        assert_eq!(point_at(&line, &along, 1e6), *line.last().unwrap());
        let mid = point_at(&line, &along, along[3] * 0.5 + along[4] * 0.5);
        assert!(mid.distance(line[3].lerp(line[4], 0.5)) < 1e-3);
        assert!((wrap(1.5 * std::f32::consts::PI) + 0.5 * std::f32::consts::PI).abs() < 1e-4);
    }

    #[test]
    fn credits_are_written_with_thousands() {
        assert_eq!(credits_text(10_000), "10,000");
        assert_eq!(credits_text(990), "990");
        assert_eq!(credits_text(1_234_567), "1,234,567");
    }

    #[test]
    fn generation_starts_at_zero_and_advances_on_mutation() {
        let mut taxis = Taxis::default();
        assert_eq!(taxis.generation(), 0);
        assert!(taxis.discovered.insert("tax.tython.temple".into()));
        taxis.generation = taxis.generation.wrapping_add(1);
        assert_eq!(taxis.generation(), 1);
    }
}

impl TaxiRide {
    /// Where the passenger is in the taxi. Nobody has a seat before the taxi is
    /// there, and a van has none at all. The clips for getting in and out move the
    /// passenger by themselves, and the body stands at the landing place again once
    /// the taxi is down.
    fn seat(&self) -> Option<viewer_bodies::own_body::Seat> {
        let has_seat = self.vehicle.ride.is_some() && self.speeder.is_some() && !self.broken;
        has_seat.then(|| viewer_bodies::own_body::Seat {
            turn: self.shown,
            at: if self.done {
                Vec3::ZERO
            } else {
                self.shown * self.rider
            },
            moves: self.done || self.board > 0.0,
        })
    }
}

/// Keeps the first person view with the passenger, from getting in to getting out,
/// and turns it with the taxi. It stays outside of a van, which has no seat.
pub(crate) fn seat(
    ride: Option<ResMut<TaxiRide>>,
    mut seat: ResMut<viewer_bodies::own_body::OwnSeat>,
    mut game: ResMut<Game>,
    time: Res<Time>,
) {
    let ride = ride.filter(|ride| !ride.broken);
    seat.0 = ride.as_deref().and_then(TaxiRide::seat);
    game.rig.sits = seat.0.is_some();
    game.rig.stays_out = ride
        .as_deref()
        .is_some_and(|ride| ride.vehicle.ride.is_none());
    let Some(mut ride) = ride.filter(|_| game.rig.in_head()) else {
        return;
    };
    let dt = time.delta_secs();
    let (facing, pitch, boarding) = (ride.yaw, ride.pitch, ride.board > 0.0);
    // The view's bearing is in the sim's ground plane (x, -z), as in `fly`.
    let facing = facing.sin().atan2(-facing.cos());
    let yaw = ride.look.ride_along(game.rig.yaw, facing, boarding, dt);
    game.rig.yaw = yaw.rem_euclid(std::f32::consts::TAU);
    let most = play::camera::PITCH_LIMIT;
    let up = game.rig.pitch + ride.look.climb(pitch, dt);
    game.rig.pitch = up.clamp(-most, most);
}

/// The passenger leans and pitches with the speeder: once the body is
/// placed for the frame, it takes the speeder's whole turn. Both turn about
/// the speeder's origin, where the passenger's feet are.
pub(crate) fn lean(
    ride: Option<Res<TaxiRide>>,
    mut bodies: Query<(&viewer_bodies::Body, &mut Transform)>,
) {
    let Some(ride) = ride else { return };
    if ride.speeder.is_none() || ride.done || ride.broken {
        return;
    }
    if let Some((_, mut t)) = bodies.iter_mut().find(|(b, _)| b.0 == sim::demo::PLAYER) {
        t.rotation = ride.shown;
        t.translation += ride.shown * ride.rider;
    }
}

/// Draws the [`Notice`], above the HUD and its windows, fading over its
/// last second.
pub(crate) fn notice(
    mut commands: Commands,
    notice: Option<ResMut<Notice>>,
    mut shown: Query<(Entity, &mut Text, &mut TextColor), With<NoticeText>>,
    time: Res<Time>,
) {
    let Some(mut notice) = notice else {
        for (e, _, _) in &shown {
            commands.entity(e).despawn();
        }
        return;
    };
    notice.left -= time.delta_secs();
    if notice.left <= 0.0 {
        commands.remove_resource::<Notice>();
        return;
    }
    let colour = Color::srgba(1.0, 0.3, 0.25, notice.left.min(1.0));
    if let Some((_, mut text, mut tint)) = shown.iter_mut().next() {
        if text.0 != notice.text {
            text.0.clone_from(&notice.text);
        }
        tint.0 = colour;
        return;
    }
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            top: Val::Percent(18.0),
            width: Val::Percent(100.0),
            ..default()
        },
        Text::new(notice.text.clone()),
        TextFont {
            font_size: FontSize::Px(24.0),
            ..default()
        },
        TextLayout::justify(Justify::Center),
        TextColor(colour),
        TextShadow {
            offset: Vec2::new(1.5, 1.5),
            color: Color::BLACK,
        },
        // Above the HUD (-1) and its windows.
        GlobalZIndex(5),
        NoticeText,
    ));
}

/// A window or ride the player left behind goes. They leave one by logging
/// out, changing area or loading a save slot, and a ride also by dying or by
/// being moved away. The window shuts, the speeder goes, the rides still
/// waiting are dropped, and the passenger stands with the camera back where
/// it was.
#[allow(clippy::too_many_arguments)]
pub(crate) fn leave(
    mut commands: Commands,
    mut game: ResMut<Game>,
    mut taxis: ResMut<Taxis>,
    area: Option<Res<viewer::AreaPlay>>,
    window: Option<Res<TaxiWindow>>,
    ride: Option<Res<TaxiRide>>,
    mut overlay: Option<ResMut<Overlay>>,
    mut bodies: Query<(&viewer_bodies::Body, &mut viewer_bodies::SkinnedBody)>,
) {
    let loaded = taxis.left_behind;
    if loaded {
        taxis.left_behind = false;
    }
    if window.is_none() && ride.is_none() {
        return;
    }
    let now = (
        area.map(|a| a.id.clone()).unwrap_or_default(),
        crate::story::current_toon(),
    );
    if window.is_some_and(|w| loaded || w.held != now) {
        if let Some(o) = overlay.as_deref_mut() {
            o.thread
                .invoke("onChangedGuiTaxiEnabled", vec![Value::Bool(false)]);
        }
        commands.remove_resource::<TaxiWindow>();
        info!("taxis: window left behind, closed");
    }
    if let Some(ride) = ride.filter(|r| loaded || r.broken || r.held != now) {
        if ride.broken {
            taxis.drop_rides();
        }
        if let Some(e) = ride.speeder {
            commands.entity(e).try_despawn();
        }
        if let Some((_, mut body)) = bodies.iter_mut().find(|(b, _)| b.0 == sim::demo::PLAYER) {
            body.cutscene_anim.clear_posture();
        }
        game.zoom_target = ride.zoom_before;
        commands.remove_resource::<TaxiRide>();
        info!("taxis: ride left behind, speeder gone");
    }
}

#[cfg(test)]
mod credit_tests {
    use super::*;

    static CREDIT_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn queue_credits_accumulates_positive_amounts_and_drains_cleanly() {
        let _guard = CREDIT_TEST_LOCK.lock().unwrap();
        let _ = take_pending_credits();

        queue_credits(0);
        queue_credits(-50);
        assert_eq!(take_pending_credits(), 0);

        queue_credits(250);
        queue_credits(175);
        assert_eq!(take_pending_credits(), 425);
        assert_eq!(take_pending_credits(), 0);
    }

    #[test]
    fn credits_text_formats_thousands() {
        assert_eq!(credits_text(10_000), "10,000");
        assert_eq!(credits_text(12_345), "12,345");
    }
}

#[cfg(test)]
mod lookout_tests {
    use super::*;

    const DT: f32 = 1.0 / 30.0;

    /// The camera after two seconds of a taxi that faces `facing`.
    fn after(look: &mut Lookout, mut yaw: f32, facing: f32) -> f32 {
        for _ in 0..60 {
            yaw = look
                .follow(yaw, facing, false, DT)
                .rem_euclid(std::f32::consts::TAU);
        }
        yaw
    }

    #[test]
    fn the_camera_comes_round_behind_the_taxi_and_turns_with_it() {
        let mut look = Lookout::default();
        let yaw = after(&mut look, 0.2, 3.0);
        assert!((yaw - 3.0).abs() < 0.03, "{yaw}");
        let yaw = after(&mut look, yaw, 6.2);
        assert!(wrap(yaw - 6.2).abs() < 0.03, "{yaw}");
    }

    #[test]
    fn a_camera_that_the_player_turned_stays_there() {
        let mut look = Lookout::default();
        let mut yaw = after(&mut look, 1.0, 1.0);
        // The stick turns it a little at a time, to the right.
        for _ in 0..30 {
            yaw = look.follow(yaw + 0.05, 1.0, false, DT);
        }
        assert!((yaw - 2.5).abs() < 0.03, "{yaw}");
        let let_go = after(&mut look, yaw, 1.0);
        assert!((let_go - yaw).abs() < 0.01, "{let_go}");
        // The taxi turns, and the view goes round with it.
        let turned = after(&mut look, let_go, 2.0);
        assert!((turned - let_go - 1.0).abs() < 0.03, "{turned}");
    }

    #[test]
    fn a_camera_that_is_held_does_not_move() {
        let mut look = Lookout::default();
        let mut yaw = after(&mut look, 1.0, 1.0);
        for i in 0..30 {
            yaw = look.follow(yaw, 1.0 + i as f32 * 0.05, true, DT);
        }
        assert!((yaw - 1.0).abs() < 0.03, "{yaw}");
    }
}

#[cfg(test)]
mod script_tests {
    use super::*;

    fn terminal(id: u64, record: &str) -> Terminal {
        Terminal {
            id,
            record: record.into(),
            name: record.into(),
            at: [0.0; 3],
            routes: vec![],
            arrival: None,
            vehicle: None,
        }
    }

    #[test]
    fn a_script_unlocks_and_locks_a_terminal() {
        let mut taxis = Taxis::default();
        let away = terminal(2, "tax.test.away");
        taxis.terminals = vec![terminal(1, "tax.test.here"), away.clone()];
        assert!(!taxis.open_to(1, &away));
        let unlock = || vec![TaxiRequest::Unlock("tax.Test.away".into())];
        assert!(taxis.change_terminals(unlock()));
        assert!(taxis.open_to(1, &away));
        assert!(!taxis.change_terminals(unlock()), "nothing new to save");
        assert!(taxis.change_terminals(vec![TaxiRequest::Lock("tax.test.away".into())]));
        assert!(!taxis.open_to(1, &away));
        assert!(taxis.known(&away), "a lock does not undo the discovery");
        assert!(taxis.change_terminals(unlock()));
        assert!(taxis.open_to(1, &away));
    }

    #[test]
    fn unlocks_and_locks_are_kept_with_the_character() {
        let dir = std::env::temp_dir().join(format!("openhero_taxi_lock_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let locked = HashSet::from(["tax.test.shut".to_string()]);
        write_locked(&dir, "7", &locked).unwrap();
        // The other writers of the file keep the lock, and it keeps theirs.
        let found = ["tax.test.open".to_string()];
        swtor_world::save::save_discovered_taxis(&dir, "7", &found).unwrap();
        let mut state = swtor_world::travel::TravelState::default();
        state.mark_discovered("mpn.test.bind");
        swtor_world::travel::save_travel_state(&dir, "7", &state).unwrap();
        assert_eq!(load_locked(&dir, "7"), locked);
        write_locked(&dir, "7", &HashSet::new()).unwrap();
        assert!(load_locked(&dir, "7").is_empty());
        assert_eq!(
            swtor_world::save::load_discovered_taxis(&dir, "7"),
            Some(found.to_vec())
        );
        assert!(swtor_world::travel::load_travel_state(&dir, "7").is_discovered("mpn.test.bind"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_ride_ends_when_the_player_dies_or_is_moved_away() {
        let at = Some(Vec3::new(10.0, 50.0, -20.0));
        let near = Some(Vec3::new(10.2, 49.5, -20.0));
        let away = Some(Vec3::new(300.0, 2.0, 40.0));
        assert!(!breaks_ride(false, false, None, near), "the first tick");
        assert!(!breaks_ride(false, false, at, near));
        assert!(breaks_ride(false, false, at, away));
        assert!(breaks_ride(true, false, at, near));
        // Once landed, only a death ends it early.
        assert!(!breaks_ride(false, true, at, away));
        assert!(breaks_ride(true, true, at, near));
    }

    #[test]
    fn a_scripted_ride_waits_while_the_player_is_dead() {
        let mut game = openhero_state::new_game(false);
        assert!(can_leave(&game));
        let me = game
            .world
            .units
            .iter_mut()
            .find(|u| u.id == sim::demo::PLAYER)
            .expect("player");
        me.hp = 0;
        assert!(!can_leave(&game));
    }

    #[test]
    fn a_loaded_slot_drops_the_rides_and_the_terminals_it_does_not_have() {
        let mut taxis = Taxis {
            toon: Some(7),
            discovered: HashSet::from(["tax.test.here".to_string()]),
            boarded: true,
            fresh: true,
            ..Default::default()
        };
        let (from, to) = ("tax.a".to_string(), "tax.b".to_string());
        taxis.line_up(vec![TaxiRequest::Queue { from, to }]);
        taxis.take_over(None);
        assert!(taxis.discovered.is_empty() && !taxis.fresh);
        assert!(taxis.waiting.is_empty() && !taxis.boarded);
        assert!(taxis.left_behind);
        taxis.take_over(Some(vec!["tax.test.away".into()]));
        assert!(taxis.discovered.contains("tax.test.away"));
    }

    #[test]
    fn a_character_without_terminals_is_read_once() {
        let mut taxis = Taxis::default();
        assert!(!taxis.is_read_for(None));
        taxis.read = true;
        assert!(taxis.is_read_for(None), "nothing found is no reason");
        assert!(!taxis.is_read_for(Some(7)));
        taxis.read_again();
        assert!(!taxis.is_read_for(None));
    }

    #[test]
    fn a_ride_that_starts_at_once_goes_before_the_held_ones() {
        let mut taxis = Taxis::default();
        let pair = |n: u32| (format!("tax.from_{n}"), format!("tax.to_{n}"));
        let take = |n: u32| {
            let (from, to) = pair(n);
            TaxiRequest::Take { from, to }
        };
        let queue = |n: u32| {
            let (from, to) = pair(n);
            TaxiRequest::Queue { from, to }
        };
        taxis.line_up(vec![queue(1), queue(2), take(3), take(4)]);
        let order: Vec<&str> = taxis.waiting.iter().map(|w| w.to.as_str()).collect();
        assert_eq!(order, ["tax.to_3", "tax.to_4", "tax.to_1", "tax.to_2"]);
        assert!(taxis.waiting[2].held && !taxis.waiting[0].held);
    }

    /// The installed game's rappel in the Elom library, which a script starts.
    /// Skipped when the game is not installed.
    #[test]
    fn the_elom_rappel_flies_its_own_path() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let Ok(install) = tor_vfs::Install::open(&root) else {
            return;
        };
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let path = |fqn: &str, points: &[[f32; 3]]| fmt_swtor::area::Path {
            id: 0,
            name: String::new(),
            fqn: fqn.into(),
            color: [0.0; 4],
            circular: false,
            smooth: false,
            points: points
                .iter()
                .map(|position| fmt_swtor::area::PathPoint {
                    id: 0,
                    position: *position,
                    rotation: [0.0; 3],
                    properties: String::new(),
                })
                .collect(),
        };
        // The area's own points are not needed to check which paths it takes.
        let paths = [
            path(
                "pth.alliance.galactic_threads.elom.rappel",
                &[[0.0, 3.0, 0.0], [0.0, 1.0, 0.0]],
            ),
            path(
                "pth.alliance.galactic_threads.elom.rappel_destination",
                &[[0.5, 0.0, 0.0]],
            ),
        ];
        let flight = scripted_flight(
            &install,
            &catalog,
            &paths,
            "tax.elom_library.rappel_source",
            "tax.elom_library.rappel_destination",
        )
        .expect("the rappel's flight");
        assert_eq!(flight.line.first(), Some(&Vec3::new(0.0, 30.0, 0.0)));
        assert_eq!(flight.line.last(), Some(&Vec3::new(5.0, 0.0, 0.0)));
        assert!(flight.vehicle.model.is_empty(), "a rope shows no vehicle");
    }
}
