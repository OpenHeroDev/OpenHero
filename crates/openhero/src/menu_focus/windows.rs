//! Which windows are open, which one is on top, and how each one closes.
//!
//! [`collect`] reads the game's own records every frame. A window that those
//! records do not know is added by its own code with [`MenuWindows::open`].

use std::sync::Arc;

use bevy::prelude::*;
use openhero_state::PadScreen;

/// The name of a window. The windows with OpenHero's frame use their frame's
/// id, such as `openhero_inventory`. The others are listed in [`ids`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct WindowId(Arc<str>);

impl WindowId {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for WindowId {
    fn from(name: &str) -> Self {
        Self(name.into())
    }
}

impl From<&String> for WindowId {
    fn from(name: &String) -> Self {
        Self(name.as_str().into())
    }
}

impl From<&WindowId> for WindowId {
    fn from(id: &WindowId) -> Self {
        id.clone()
    }
}

impl PartialEq<str> for WindowId {
    fn eq(&self, other: &str) -> bool {
        &*self.0 == other
    }
}

impl PartialEq<&str> for WindowId {
    fn eq(&self, other: &&str) -> bool {
        &*self.0 == *other
    }
}

/// The names of the windows that have no frame of OpenHero's, and of the few
/// framed ones that this module treats in a special way.
pub(crate) mod ids {
    pub(crate) const MISSION_LOG: &str = "mission_log";
    pub(crate) const MAP: &str = "map";
    pub(crate) const GALAXY_MAP: &str = "galaxy_map";
    pub(crate) const SHIP: &str = "ship";
    pub(crate) const CREW_SKILLS: &str = "crew_skills";
    pub(crate) const LAYOUT_EDITOR: &str = "layout_editor";
    pub(crate) const TAXI: &str = "taxi";
    pub(crate) const ELEVATOR: &str = "elevator";
    pub(crate) const REWARDS: &str = "mission_rewards";
    pub(crate) const LOOT: &str = "loot";
    pub(crate) const DEFEAT: &str = "defeat";
    pub(crate) const SHUTTLES: &str = "shuttles";
    /// The area picker, which has a frame only with the SWTOR HUD.
    pub(crate) const AREAS: &str = "openhero_travel";
    /// The enemy spawner, for which the same is true.
    pub(crate) const SPAWNER: &str = "openhero_spawner";
    pub(crate) const PREFERENCES: &str = "openhero_preferences";
    pub(crate) const ESCAPE: &str = "openhero_escape";
    pub(crate) const CHARACTER_SELECT: &str = "character_select";
    pub(crate) const CHARACTER_CREATOR: &str = "character_creator";
    /// A window of the movie that has no flag of its own, such as the
    /// mailbox. See [`super::MenuWindows::set_movie_windows`].
    pub(crate) const MOVIE_WINDOW: &str = "movie_window";
    /// A question or a message of the movie.
    pub(crate) const DIALOG: &str = "movie_dialog";
    /// The movie's right-click menu.
    pub(crate) const CONTEXT_MENU: &str = "movie_context_menu";
    pub(crate) const WARZONE_INVITE: &str = "warzone_invite";
}

/// Where a window lies. Windows of a higher layer are above those of a lower
/// one. Inside a layer the window opened or raised last is on top.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(crate) enum Layer {
    /// Something on the screen that is not a window, such as the quickbar.
    /// It never takes the focus by itself. The focus can reach it only while
    /// the player carries an item.
    Passive,
    #[default]
    Window,
    /// A window that hides the others, such as the Escape menu and the defeat
    /// window. It is modal, as are all the layers above it.
    Over,
    /// A question that has to be answered first.
    Question,
    /// A short list, such as a right-click menu or the list of options.
    List,
    /// The on-screen keyboard.
    Keyboard,
}

impl Layer {
    /// Whether the focus cannot leave the window.
    pub(crate) fn is_modal(self) -> bool {
        self >= Layer::Over
    }
}

/// How B and Start close a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Closer {
    /// The window reads [`super::MenuAct::Close`] and closes itself.
    #[default]
    Window,
    /// This module closes it on the same path as the Escape key. The window
    /// hears nothing. It has to be in the Escape order of `WindowRegistry`.
    Escape,
    /// A window that only the Escape key's code knows how to close. This is
    /// the name it has in the Escape order.
    Shipped(&'static str),
    /// The movie's question. `flash.rs` hears [`super::MenuAct::Close`] and
    /// presses the question's Cancel button. The Escape key's code would only
    /// end the typing while the question has a text field.
    Dialog,
    /// The loot window.
    Loot,
    /// B does nothing, as at the defeat window.
    Never,
}

/// One open window.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OpenWindow {
    pub id: WindowId,
    pub layer: Layer,
    pub closer: Closer,
    /// Where it is, in physical pixels. Without it the focus cannot tell
    /// which targets of the windows below are hidden.
    pub rect: Option<Rect>,
    /// It keeps the gamepad when combat starts, as questions do.
    pub keeps_pad: bool,
    /// It reads the gamepad with its own code, as the Lightsaber Workbench
    /// does. The focus stays away while no modal window is above it.
    pub reads_pad: bool,
    /// It can open without the player, as a mission's reward does. It does
    /// not take the gamepad during a fight.
    pub opens_itself: bool,
}

impl OpenWindow {
    pub(crate) fn new(id: impl Into<WindowId>) -> Self {
        Self {
            id: id.into(),
            layer: Layer::Window,
            closer: Closer::Window,
            rect: None,
            keeps_pad: false,
            reads_pad: false,
            opens_itself: false,
        }
    }

    pub(crate) fn layer(mut self, layer: Layer) -> Self {
        self.layer = layer;
        self
    }

    pub(crate) fn closer(mut self, closer: Closer) -> Self {
        self.closer = closer;
        self
    }

    /// In physical pixels.
    pub(crate) fn rect(mut self, rect: Option<Rect>) -> Self {
        self.rect = rect;
        self
    }

    pub(crate) fn keeps_pad(mut self) -> Self {
        self.keeps_pad = true;
        self
    }

    pub(crate) fn reads_pad(mut self) -> Self {
        self.reads_pad = true;
        self
    }

    /// A question: modal, and it keeps the gamepad in combat.
    pub(crate) fn question(id: impl Into<WindowId>) -> Self {
        Self::new(id).layer(Layer::Question).keeps_pad()
    }

    pub(crate) fn is_passive(&self) -> bool {
        self.layer == Layer::Passive
    }
}

/// The open windows.
#[derive(Resource, Debug, Default)]
pub(crate) struct MenuWindows {
    /// The lowest first.
    list: Vec<OpenWindow>,
    /// The order in which windows were opened or raised.
    order: Vec<WindowId>,
    /// Windows whose own code reported them.
    own: Vec<OpenWindow>,
    /// The movie's windows by name, once something reads them.
    movie: Option<Vec<OpenWindow>>,
    opened: Vec<WindowId>,
    closed: Vec<WindowId>,
}

impl MenuWindows {
    /// Reports a window that this module does not find by itself. It stays
    /// open until [`MenuWindows::close`]. Another call for the same window
    /// changes it, for example when it has moved. A report replaces what this
    /// module found out about a window of the same name.
    pub(crate) fn open(&mut self, window: OpenWindow) {
        match self.own.iter_mut().find(|w| w.id == window.id) {
            Some(known) => *known = window,
            None => self.own.push(window),
        }
    }

    /// Takes back a window reported with [`MenuWindows::open`].
    pub(crate) fn close(&mut self, id: &str) {
        self.own.retain(|w| w.id != *id);
    }

    /// Gives the movie's own windows by name, such as the mailbox. They take
    /// the place of the one nameless [`ids::MOVIE_WINDOW`]. Windows that have
    /// a flag in the overlay, such as the map, do not belong in it.
    pub(crate) fn set_movie_windows(&mut self, windows: Option<Vec<OpenWindow>>) {
        self.movie = windows;
    }

    /// All open windows, the lowest first.
    pub(crate) fn iter(&self) -> impl DoubleEndedIterator<Item = &OpenWindow> {
        self.list.iter()
    }

    pub(super) fn list(&self) -> &[OpenWindow] {
        &self.list
    }

    /// The highest window that takes the focus.
    pub(crate) fn top(&self) -> Option<&OpenWindow> {
        self.list.iter().rev().find(|w| !w.is_passive())
    }

    pub(crate) fn get(&self, id: &str) -> Option<&OpenWindow> {
        self.list.iter().find(|w| w.id == *id)
    }

    pub(crate) fn is_open(&self, id: &str) -> bool {
        self.get(id).is_some()
    }

    /// The windows that opened since the last frame, in that order.
    pub(crate) fn opened(&self) -> &[WindowId] {
        &self.opened
    }

    /// The windows that closed since the last frame.
    pub(crate) fn closed(&self) -> &[WindowId] {
        &self.closed
    }

    /// Puts a window above the others of its layer.
    pub(crate) fn raise(&mut self, id: &str) {
        if let Some(at) = self.order.iter().position(|w| *w == *id) {
            let id = self.order.remove(at);
            self.order.push(id);
            self.sort();
        }
    }

    /// Takes over what is open now. `found` comes from the game's records.
    pub(super) fn update(&mut self, found: Vec<OpenWindow>) {
        let mut now: Vec<OpenWindow> = Vec::with_capacity(found.len() + self.own.len());
        for window in found.into_iter().chain(self.own.iter().cloned()) {
            match now.iter_mut().find(|w| w.id == window.id) {
                Some(known) => *known = window,
                None => now.push(window),
            }
        }
        let is_now = |id: &WindowId| now.iter().any(|w| w.id == *id);
        self.closed = self
            .order
            .iter()
            .filter(|id| !is_now(id))
            .cloned()
            .collect();
        self.order.retain(|id| is_now(id));
        self.opened = now
            .iter()
            .filter(|w| !self.order.contains(&w.id))
            .map(|w| w.id.clone())
            .collect();
        self.order.extend(self.opened.iter().cloned());
        self.list = now;
        self.sort();
    }

    fn sort(&mut self) {
        let order = &self.order;
        let place = |id: &WindowId| order.iter().position(|o| o == id);
        self.list.sort_by_key(|w| (w.layer, place(&w.id)));
    }
}

/// What the rest of the game means for the focus.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct MenuContext {
    /// The player is fighting.
    pub in_combat: bool,
    /// A text field has the keys.
    pub typing: bool,
    /// Something else reads the gamepad with its own code.
    pub other_reader: Option<Reader>,
}

/// What reads the gamepad with its own code while the focus waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reader {
    /// A conversation. Either the player can choose a reply, or someone
    /// speaks. The gamepad says the reply that is lit, and none is at first.
    Conversation { replies: bool, lit: bool },
    /// Preferences while it waits for a new binding. The Start button either
    /// leaves that or is bound.
    Binding { start_leaves: bool },
    /// An older screen.
    Screen,
}

/// The windows that Bevy resources stand for.
#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct Pickers<'w> {
    areas: Option<Res<'w, viewer::chooser::Picker>>,
    enemies: Option<Res<'w, crate::spawner::EnemyPicker>>,
    shuttles: Option<Res<'w, viewer_area::area_exits::ShuttlePicker>>,
}

/// The records of the SWTOR HUD and its windows.
#[cfg(feature = "flash_hud")]
#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct Hud<'w, 's> {
    overlay: Option<Res<'w, crate::flash::Overlay>>,
    frames: Option<Res<'w, crate::flash::window_frame::RustWindowFrames>>,
    preferences: Option<Res<'w, crate::flash::preferences_ui::PreferencesState>>,
    taxi: Option<Res<'w, crate::taxi::TaxiWindow>>,
    elevator: Option<Res<'w, crate::elevators::ElevatorWindow>>,
    rewards: Option<Res<'w, crate::flash::mission_reward::PendingRewards>>,
    screens: Query<'w, 's, &'static Window, With<bevy::window::PrimaryWindow>>,
    loading: Query<'w, 's, (), With<crate::LoadingScreen>>,
}

/// Reads which windows are open, and what else decides who gets the gamepad.
/// None of the game's records has to exist, so this also runs in the launcher.
pub(super) fn collect(
    mut windows: ResMut<MenuWindows>,
    mut context: ResMut<MenuContext>,
    game: Option<Res<crate::Game>>,
    pickers: Pickers,
    #[cfg(feature = "flash_hud")] hud: Hud,
    #[cfg(feature = "flash_hud")] mut last_front: Local<Option<String>>,
) {
    let mut found = Vec::new();
    let mut now = MenuContext::default();
    if let Some(game) = game.as_deref() {
        now.in_combat = game
            .world
            .unit(sim::demo::PLAYER)
            .is_some_and(|u| u.in_combat);
        // The enemy spawner uses the creator's flag, but it is a window here.
        now.other_reader = openhero_state::pad_screen(game).and_then(|screen| match screen {
            // SWTOR's creator sets the same flag, but it is a window here.
            PadScreen::Creator => {
                #[cfg(feature = "flash_hud")]
                let window = crate::ccs::active();
                #[cfg(not(feature = "flash_hud"))]
                let window = false;
                (pickers.enemies.is_none() && !window).then_some(Reader::Screen)
            }
            PadScreen::Options => Some(Reader::Screen),
            PadScreen::Conversation => game.talk.as_ref().map(|t| Reader::Conversation {
                replies: t.wheel_visible(),
                lit: t.lit().is_some(),
            }),
        });
    }
    #[cfg(feature = "flash_hud")]
    {
        now.typing = hud.overlay.as_deref().is_some_and(|o| o.typing());
        let binding = hud.preferences.as_deref();
        let binding = binding.and_then(|p| p.waits_for_binding());
        let binding = binding.map(|start_leaves| Reader::Binding { start_leaves });
        now.other_reader = now.other_reader.or(binding);
        hud.windows(game.as_deref(), windows.movie.as_deref(), &mut found);
    }
    // These three handle the Escape key themselves.
    for (open, id) in [
        (pickers.areas.is_some(), ids::AREAS),
        (pickers.enemies.is_some(), ids::SPAWNER),
        (pickers.shuttles.is_some(), ids::SHUTTLES),
    ] {
        if !open {
            continue;
        }
        match found.iter_mut().find(|w| w.id == id) {
            Some(known) => known.closer = Closer::Window,
            None => found.push(OpenWindow::new(id)),
        }
    }
    windows.update(found);
    if *context != now {
        *context = now;
    }

    // A click with the mouse raises a frame. The focus follows that order.
    #[cfg(feature = "flash_hud")]
    {
        let front = hud.front(&windows);
        if front != *last_front {
            if let Some(id) = &front {
                windows.raise(id);
            }
            *last_front = front;
        }
    }
}

#[cfg(feature = "flash_hud")]
impl Hud<'_, '_> {
    fn windows(
        &self,
        game: Option<&crate::Game>,
        movie: Option<&[OpenWindow]>,
        found: &mut Vec<OpenWindow>,
    ) {
        let Some(o) = self.overlay.as_deref() else {
            return;
        };
        if !o.shown || game.is_some_and(crate::Game::hud_out_of_sight) {
            return;
        }
        let selecting = crate::charselect::active();
        if crate::ccs::active() {
            found.push(OpenWindow::new(ids::CHARACTER_CREATOR));
        } else if selecting && self.loading.is_empty() {
            // Nothing under the loading screen can be chosen, and the focus
            // starts on the selected character once it is gone.
            found.push(OpenWindow::new(ids::CHARACTER_SELECT).closer(Closer::Never));
        }

        // OpenHero's frames, and the menus that addons add.
        let scale = self.screens.single().map_or(1.0, Window::scale_factor);
        for entry in o.windows.iter_entries().filter(|w| w.open) {
            let rect = self
                .frames
                .as_deref()
                .and_then(|f| f.outer_rect(&entry.id))
                .map(|r| r.map(|side| side * scale))
                .map(|[x0, y0, x1, y1]| Rect::new(x0, y0, x1, y1));
            let over = entry.modal
                || entry.id == ids::ESCAPE
                // Nothing beside Preferences gets the mouse there.
                || (selecting && entry.id == ids::PREFERENCES);
            let closer = if entry.closes_on_escape {
                Closer::Escape
            } else {
                Closer::Never
            };
            let mut window = OpenWindow::new(&entry.id)
                .layer(if over { Layer::Over } else { Layer::Window })
                .closer(closer)
                .rect(rect);
            window.reads_pad = entry.id == crate::flash::saber_bench::ID;
            found.push(window);
        }

        // SWTOR's own windows, whose flags the overlay holds. The first group
        // is also in the movie's list of windows that a player clicks in.
        let taxi = self.taxi.is_some();
        let elevator = self.elevator.is_some();
        let rewards = self.rewards.as_deref().is_some_and(|r| r.window_open);
        let mut in_movie_list = false;
        for (open, id, shipped) in [
            (o.map_open, ids::MAP, "__shipped:map"),
            (o.galaxy_map_open, ids::GALAXY_MAP, "__shipped:galaxy_map"),
            (o.ship_open, ids::SHIP, "__shipped:ship"),
            (
                o.crew_skills_open,
                ids::CREW_SKILLS,
                "__shipped:crew_skills",
            ),
            (o.layout_editor_open, ids::LAYOUT_EDITOR, "__shipped:layout"),
            (taxi, ids::TAXI, "__shipped:taxi"),
            (elevator, ids::ELEVATOR, "__shipped:elevator"),
            (rewards, ids::REWARDS, "__shipped:pending_rewards"),
        ] {
            if open {
                in_movie_list = true;
                let mut window = OpenWindow::new(id).closer(Closer::Shipped(shipped));
                window.opens_itself = id == ids::REWARDS;
                found.push(window);
            }
        }
        if o.mission_log_open {
            let closer = Closer::Shipped("__shipped:mission_log");
            found.push(OpenWindow::new(ids::MISSION_LOG).closer(closer));
        }
        if o.loot_open {
            found.push(OpenWindow::new(ids::LOOT).closer(Closer::Loot));
        }
        if o.death_window_open {
            found.push(
                OpenWindow::new(ids::DEFEAT)
                    .layer(Layer::Over)
                    .closer(Closer::Never)
                    .keeps_pad(),
            );
        }

        // What the movie has open by itself.
        let in_movie = o.thread.movie_windows();
        match movie {
            Some(named) => found.extend(named.iter().cloned()),
            None if in_movie.window && !in_movie_list => {
                found.push(OpenWindow::new(ids::MOVIE_WINDOW));
            }
            None => {}
        }
        if o.windows.warzone_invite_open() {
            found.push(OpenWindow::question(ids::WARZONE_INVITE));
        }
        if o.windows.dialog_open() {
            found.push(OpenWindow::question(ids::DIALOG).closer(Closer::Dialog));
        }
        if in_movie.context_menu {
            found.push(OpenWindow::new(ids::CONTEXT_MENU).layer(Layer::List));
        }
    }

    /// The highest of the open frames.
    fn front(&self, windows: &MenuWindows) -> Option<String> {
        let frames = self.frames.as_deref()?;
        windows
            .iter()
            .map(|w| w.id.as_str())
            .filter(|id| frames.is_open(id))
            .max_by_key(|id| frames.content_z_index(id))
            .map(str::to_string)
    }
}

/// The windows that B or Start asked to close.
#[derive(Resource, Debug, Default)]
pub(super) struct Closing {
    /// One window, asked for this frame.
    pub one: Option<WindowId>,
    /// Every window, one after another.
    pub all: bool,
    /// The window whose closing is awaited, for how long already, and how
    /// often it was asked.
    waits_for: Option<(WindowId, f32, u8)>,
}

/// How long a window may take to close before it is asked again, in seconds.
const CLOSE_LIMIT: f32 = 0.5;
/// How often a window is asked before it and the others are left open. A
/// window with pages, such as the galaxy map, goes back one page each time.
const CLOSE_TRIES: u8 = 4;

impl Closing {
    /// The window to close this frame.
    pub(super) fn step(&mut self, windows: &MenuWindows, seconds: f32) -> Option<WindowId> {
        if let Some(id) = self.one.take() {
            return windows.is_open(id.as_str()).then_some(id);
        }
        if !self.all {
            self.waits_for = None;
            return None;
        }
        // A question that comes up has to be answered first, and a window
        // that B cannot close stays.
        let stays = |w: &OpenWindow| w.layer == Layer::Question || w.closer == Closer::Never;
        let Some(top) = windows.top().filter(|w| !stays(w)) else {
            self.all = false;
            return None;
        };
        if let Some((id, waited, tries)) = &mut self.waits_for {
            if *id == top.id {
                *waited += seconds;
                if *waited <= CLOSE_LIMIT {
                    return None;
                }
                if *tries >= CLOSE_TRIES {
                    self.all = false;
                    return None;
                }
                (*waited, *tries) = (0.0, *tries + 1);
                return Some(top.id.clone());
            }
            // Closing one window opened another.
            if windows.opened().contains(&top.id) {
                self.all = false;
                return None;
            }
        }
        self.waits_for = Some((top.id.clone(), 0.0, 1));
        Some(top.id.clone())
    }
}

/// Closes a window that this module can close. Answers false when the window
/// has to do it.
pub(super) fn shut(
    window: &OpenWindow,
    game: Option<&mut crate::Game>,
    #[cfg(feature = "flash_hud")] overlay: Option<&mut crate::flash::Overlay>,
) -> bool {
    #[cfg(feature = "flash_hud")]
    if let Some(o) = overlay {
        // `flash::input::escape` closes the highest window of its own order,
        // so this one goes to the top of that order first.
        match window.closer {
            Closer::Escape => {
                o.windows.set_focused(window.id.as_str(), true);
                o.windows.push_escape(window.id.as_str());
            }
            Closer::Shipped(name) => o.windows.push_escape(name),
            Closer::Loot => {
                o.loot_commands
                    .push(("cmdCloseLootWindow".to_string(), None));
                return true;
            }
            Closer::Never => return true,
            Closer::Window | Closer::Dialog => return false,
        }
        if let Some(game) = game {
            game.escape = true;
        }
        return true;
    }
    let _ = game;
    window.closer == Closer::Never
}
