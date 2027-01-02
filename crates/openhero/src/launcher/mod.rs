//! The launcher (`--launcher`): a small window in SWTOR's own window frame
//! that starts the game, downloads the newest build from GitHub, lists what is
//! new in it and turns addons on and off.
//!
//! The launcher is an app of its own. It loads no HUD movie and no area. Play
//! closes it and starts the chosen build as a new program, because Bevy's
//! event loop cannot run twice in one.
//!
//! The controls are SWTOR's own, from [`crate::flash::retail_ui`]. The launcher
//! also runs on a computer without SWTOR, so every control has plain colours
//! and a border of its own, which show while there is no art.
//!
//! A gamepad uses it through [`crate::menu_focus`]. The D-pad reaches every
//! button and every line of the changelog, LB and RB change the tab, and the
//! right stick scrolls. B and Start do nothing, so they cannot end the
//! launcher by accident. The frame's close button does that.

mod builds;
mod sha256;

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use bevy::input::mouse::MouseScrollUnit;
use bevy::prelude::*;
use bevy::render::RenderPlugin;
use bevy::render::settings::{Backends, RenderCreation, WgpuSettings};
use bevy::ui::RelativeCursorPosition;
use bevy::window::{CompositeAlphaMode, PrimaryWindow, WindowFocused};
use bevy::winit::{UpdateMode, WinitSettings};

use crate::addon_runtime::{AddonCatalog, AddonView, catalog_of};
use crate::flash::preferences_ui::addons_page::format_metadata_line;
use crate::flash::retail_ui::{
    CANNOT_PAY, HEADING, Look, Part, PointerState, RetailControl, RetailPiece, RetailScroll,
    SIZE_BODY, SIZE_HEADING, SIZE_SMALL, Style, TEXT, TEXT_BRIGHT, widgets,
};
use crate::flash::ui_theme::{self, ButtonKind};
use crate::flash::window_frame::{
    RustFrameAnchor, RustFrameChrome, RustFrameDragZone, RustFrameRoot, RustFrameSpec,
    RustWindowFrames, scrolled_into_view, sync_rust_window_frames,
};
use crate::flash::{GameUiFont, GameUiFontBold, StandaloneFramePlugin};
use crate::menu_focus::{
    Closer, Dir, MenuAct, MenuFocus, MenuFocusPlugin, MenuFocusSettings, MenuHand, MenuPress,
    MenuScroll, MenuTarget, MenuTargets, MenuWindows, Neighbour, OpenWindow, ScrollBy, TargetId,
    TargetKey, WindowTraits,
};
use builds::{Builds, Changes, Found, Progress, Release};

/// The argument that opens the launcher.
pub(crate) const FLAG: &str = "--launcher";

const FRAME: &str = "openhero_launcher";
const SIZE: Vec2 = Vec2::new(760.0, 660.0);

/// The frame's inner edges, as `docs/DOCKED-BEVY-PANELS.md` gives them, but 6
/// less at the right and at the bottom. The same strip of blue is then at the
/// left, at the right and at the bottom.
const INSET: UiRect = UiRect {
    left: Val::Px(18.0),
    top: Val::Px(62.0),
    right: Val::Px(20.0),
    bottom: Val::Px(40.0),
};

/// How often the launcher looks for changes while it is in front. Bevy does not
/// wake up for a gamepad, so with one the launcher looks once per picture.
const WITHOUT_PAD: Duration = Duration::from_millis(100);
const WITH_PAD: Duration = Duration::from_millis(16);

/// How much of the list shows beyond a line that a gamepad scrolls into view.
/// An addon's button then comes with its name.
const SCROLL_ROOM: f32 = 30.0;

/// How much larger than SWTOR's other buttons Play is.
const PLAY_SCALE: f32 = 1.5;
const TAB_SIZE: Vec2 = Vec2::new(130.0, 32.0);
/// The height of the row with the tabs and the buttons beside them. The tabs
/// stand on the box under the row, and the buttons keep away from it.
const TAB_ROW: f32 = 41.0;
/// The gap between the edge of a box and what is in it, and between a list and
/// its scroll bar.
const PADDING: f32 = 8.0;
/// The height of a checkbox or a radio button with its text.
const CHOICE_HEIGHT: f32 = 24.0;
/// The width of an addon's checkbox. It is the same for ON and OFF.
const SWITCH_WIDTH: f32 = 64.0;
/// The thin scroll bar's width in SWTOR's windows.
const BAR_WIDTH: f32 = 11.0;

/// What Play chose, for `run` to start once the window has closed.
static PLAY: Mutex<Option<Start>> = Mutex::new(None);

struct Start {
    program: PathBuf,
    /// A downloaded build runs in its own folder, where its `data` is.
    folder: Option<PathBuf>,
}

/// Tells wgpu to draw DirectX 12 windows through DirectComposition, the only
/// way they can be see-through on Windows.
const DX12_PRESENTATION: &str = "WGPU_DX12_PRESENTATION_SYSTEM";

/// Whether the desktop shows through the window around the frame. Asking for
/// a blend the driver does not have ends the program, so this is only asked
/// for where it is always there: on Wayland with Vulkan, and on Windows with
/// DirectX 12 through DirectComposition. X11 drivers differ, so there the
/// window stays dark.
fn see_through() -> bool {
    let set = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    if set("WGPU_BACKEND") {
        return false;
    }
    if cfg!(windows) {
        !set(DX12_PRESENTATION)
    } else {
        cfg!(target_os = "linux") && (set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET"))
    }
}

/// The game's renderer settings, but with only DirectX 12 for a see-through
/// window on Windows.
fn render_plugin(see_through: bool) -> RenderPlugin {
    if !(cfg!(windows) && see_through) {
        return crate::render_plugin();
    }
    RenderPlugin {
        render_creation: RenderCreation::Automatic(Box::new(WgpuSettings {
            backends: Some(Backends::DX12),
            ..default()
        })),
        ..default()
    }
}

/// Whether the addon tab is shown. It is left out while no addon is
/// installed, but not when there is a problem to tell the player about.
fn shows_addons(addons: Option<&AddonCatalog>) -> bool {
    addons.is_none_or(|a| !a.entries.is_empty() || !a.notices.is_empty())
}

/// The player's settings for menus on a gamepad. The launcher always works
/// with one, because it is not part of the game that the switch is about.
fn pad_settings(saved: &input::options::GamepadMenus) -> MenuFocusSettings {
    MenuFocusSettings {
        enabled: true,
        ..crate::flash::preferences_ui::menu_focus_settings(saved)
    }
}

/// Shows the launcher, then starts the game if Play was pressed.
pub(crate) fn run() {
    let see_through = see_through();
    if cfg!(windows) && see_through {
        // SAFETY: changing the environment is safe on Windows at any time.
        // This runs there only.
        unsafe { std::env::set_var(DX12_PRESENTATION, "Visual") };
    }
    let install = tor_vfs::Install::find().and_then(|root| {
        tor_vfs::Install::open(&root)
            .inspect_err(|e| eprintln!("launcher: {} could not be opened: {e}", root.display()))
            .ok()
    });
    let mut app = App::new();
    crate::insert_dlss_project_id(&mut app);
    if let Some(install) = install {
        app.insert_resource(viewer::SharedInstall(Arc::new(install)));
    }
    app.add_plugins(DefaultPlugins.set(render_plugin(see_through)).set(WindowPlugin {
        primary_window: Some(Window {
            title: "OpenHero launcher".into(),
            resolution: (SIZE.x as u32, SIZE.y as u32).into(),
            resizable: false,
            // The frame has its own title and close button.
            decorations: false,
            transparent: see_through,
            composite_alpha_mode: if see_through {
                CompositeAlphaMode::PreMultiplied
            } else {
                CompositeAlphaMode::Auto
            },
            ..default()
        }),
        ..default()
    }))
    .insert_resource(pad_settings(&crate::config::load_gameplay().gamepad_menus))
    .add_plugins((
        StandaloneFramePlugin,
        crate::window_brand::WindowBrandPlugin,
        MenuFocusPlugin,
    ))
    .insert_resource(ClearColor(if see_through {
        Color::NONE
    } else {
        Color::srgb(0.008, 0.02, 0.036)
    }))
    // Drawn when something happens, and often enough for the progress bar.
    .insert_resource(WinitSettings {
        focused_mode: UpdateMode::reactive(WITHOUT_PAD),
        unfocused_mode: UpdateMode::reactive_low_power(Duration::from_millis(250)),
    })
    .add_systems(Startup, start)
    .add_systems(
        Update,
        (
            window_moves_and_closes.after(sync_rust_window_frames),
            (
                look_for_addons,
                take_answers,
                use_pad,
                press,
                draw,
                show_progress,
                hover,
                drag_bar,
                scroll,
                place_bar,
                clear_page,
            )
                .chain(),
        ),
    )
    .run();

    // Leaves no half-done download behind.
    builds::stop();
    if let Some(worker) = INSTALLER.lock().ok().and_then(|mut w| w.take()) {
        let _ = worker.join();
    }
    let chosen = PLAY.lock().ok().and_then(|mut p| p.take());
    if let Some(start) = chosen {
        let error = start_game(&start, see_through);
        eprintln!("could not start {}: {error}", start.program.display());
    }
}

/// Replaces the launcher with the game. Returns only when that failed.
fn start_game(start: &Start, see_through: bool) -> std::io::Error {
    let mut command = std::process::Command::new(&start.program);
    if cfg!(windows) && see_through {
        // The game chooses how it draws by itself.
        command.env_remove(DX12_PRESENTATION);
    }
    // Whatever else the launcher was given is meant for the game.
    command.args(std::env::args_os().skip(1).filter(|a| a != FLAG));
    if let Some(folder) = &start.folder {
        command.current_dir(folder);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.exec()
    }
    #[cfg(not(unix))]
    {
        match command.spawn() {
            Ok(_) => std::process::exit(0),
            Err(error) => error,
        }
    }
}

/// The thread that installs an update, so closing can wait for it to tidy up.
static INSTALLER: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

enum Answer {
    Checked(Result<Found, String>),
    Installed(String, Result<(), String>),
    Addons(AddonCatalog, Option<String>),
}

/// What the lower half of the window lists.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Changelog,
    Addons,
}

/// The line under the update heading.
#[derive(Clone)]
struct Line {
    text: String,
    bad: bool,
}

#[derive(Resource)]
struct Launcher {
    /// This copy was built from source, so it has no updates and Play always
    /// starts it. `builds` is none then.
    from_source: bool,
    builds: Option<Builds>,
    tags: Vec<String>,
    /// The downloaded build Play starts, or none for this copy.
    current: Option<String>,
    release: Option<Release>,
    /// What is new in the last builds, newest first, or why it is not known.
    changes: Option<Result<Vec<Changes>, String>>,
    tab: Tab,
    checking: bool,
    installing: Option<Release>,
    progress: Arc<Progress>,
    /// What the last check, update or start had to say.
    said: Option<Line>,
    addons: Option<AddonCatalog>,
    addons_busy: bool,
    addons_error: Option<String>,
    send: mpsc::Sender<Answer>,
    answers: Mutex<mpsc::Receiver<Answer>>,
    dirty: bool,
}

impl Launcher {
    fn read_builds(&mut self) {
        self.tags = self.builds.as_ref().map(Builds::tags).unwrap_or_default();
        self.current = self.builds.as_ref().and_then(Builds::current);
        self.dirty = true;
    }

    fn check(&mut self) {
        if self.checking || self.installing.is_some() {
            return;
        }
        self.checking = true;
        self.said = None;
        self.dirty = true;
        let send = self.send.clone();
        std::thread::spawn(move || {
            let _ = send.send(Answer::Checked(builds::check()));
        });
    }

    fn install(&mut self) {
        let (Some(builds), Some(release), None) =
            (self.builds.clone(), self.release.clone(), &self.installing)
        else {
            return;
        };
        self.installing = Some(release.clone());
        self.progress = Arc::default();
        self.said = None;
        self.dirty = true;
        let send = self.send.clone();
        let progress = self.progress.clone();
        let worker = std::thread::spawn(move || {
            let done = builds.install(&release, &progress);
            let _ = send.send(Answer::Installed(release.tag, done));
        });
        if let Ok(mut slot) = INSTALLER.lock() {
            *slot = Some(worker);
        }
    }

    /// Changes one addon, or only reads the folder again, on a worker.
    fn addons(&mut self, install: Option<&viewer::SharedInstall>, change: Option<(String, bool)>) {
        let Some(install) = install.map(|i| i.0.clone()) else {
            return;
        };
        if self.addons_busy {
            return;
        }
        self.addons_busy = true;
        let send = self.send.clone();
        std::thread::spawn(move || {
            let error = match change {
                Some((id, on)) => install
                    .set_addon_on(&id, on)
                    .err()
                    .map(|e| format!("The choice for {id} could not be saved: {e}")),
                None => {
                    install.rescan_overrides();
                    None
                }
            };
            let _ = send.send(Answer::Addons(catalog_of(&install), error));
        });
    }

    /// Whether Play already starts the newest build on GitHub.
    fn up_to_date(&self) -> bool {
        self.release.as_ref().is_some_and(|r| match &self.current {
            Some(tag) => *tag == r.tag,
            None => r.is_commit(viewer::crash::build_hash()),
        })
    }

    /// The tab shown. The addon tab can go away while it is chosen.
    fn tab(&self) -> Tab {
        if shows_addons(self.addons.as_ref()) {
            self.tab
        } else {
            Tab::Changelog
        }
    }

    /// Whether Play starts the build that `changes` is about.
    fn plays(&self, changes: &Changes) -> bool {
        match &self.current {
            Some(tag) => *tag == changes.tag,
            None => builds::is_commit(&changes.commit, viewer::crash::build_hash()),
        }
    }

    /// The status line of the update card.
    fn line(&self) -> Line {
        let good = |text: String| Line { text, bad: false };
        if let Some(said) = &self.said {
            return said.clone();
        }
        if let Some(release) = &self.installing {
            return good(format!("Downloading {}.", release.tag));
        }
        if self.checking {
            return good("Checking GitHub for a newer build.".into());
        }
        if self.from_source {
            return good("This copy is built from source, so updates are turned off.".into());
        }
        let Some(r) = &self.release else {
            return good("The launcher has not checked for updates yet.".into());
        };
        let day = r.published.split('T').next().unwrap_or(&r.published);
        if self.up_to_date() {
            good(format!("You have the newest build, {}, from {day}.", r.tag))
        } else if self.tags.contains(&r.tag) {
            good(format!(
                "The newest build, {} from {day}, is downloaded but not selected.",
                r.tag
            ))
        } else {
            good(format!(
                "The newest build on GitHub is {} from {day}. The download is {} MB.",
                r.tag,
                r.size / 1_000_000
            ))
        }
    }
}

fn start(
    mut commands: Commands,
    install: Option<Res<viewer::SharedInstall>>,
    mut frames: ResMut<RustWindowFrames>,
) {
    commands.spawn(Camera2d);
    frames.register(RustFrameSpec {
        id: FRAME.into(),
        title: "OpenHero".into(),
        chrome: RustFrameChrome::DockedPanel,
        width: SIZE.x,
        height: SIZE.y,
        anchor: RustFrameAnchor::Center,
        close_on_escape: false,
    });
    frames.open(FRAME, SIZE);
    let (send, answers) = mpsc::channel();
    let from_source = std::env::current_exe().is_ok_and(|exe| builds::from_source(&exe));
    let mut launcher = Launcher {
        from_source,
        builds: (!from_source).then(Builds::open).flatten(),
        tags: Vec::new(),
        current: None,
        release: None,
        changes: None,
        tab: Tab::Changelog,
        checking: false,
        installing: None,
        progress: Arc::default(),
        said: None,
        addons: install.as_ref().map(|i| catalog_of(&i.0)),
        addons_busy: false,
        addons_error: None,
        send,
        answers: Mutex::new(answers),
        dirty: true,
    };
    launcher.read_builds();
    launcher.check();
    commands.insert_resource(launcher);
}

/// The frame fills the window, so its title bar moves the window and its
/// close button ends the launcher.
fn window_moves_and_closes(
    mut frames: ResMut<RustWindowFrames>,
    mut mouse: ResMut<ButtonInput<MouseButton>>,
    mut zones: Query<&mut Interaction, With<RustFrameDragZone>>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
    mut exit: MessageWriter<AppExit>,
) {
    if !frames.drain_closed().is_empty() {
        exit.write(AppExit::Success);
    }
    if !mouse.just_pressed(MouseButton::Left) {
        return;
    }
    for mut zone in &mut zones {
        if *zone == Interaction::Pressed
            && let Ok(mut window) = windows.single_mut()
        {
            window.start_drag_move();
            // The desktop takes the mouse from here and never reports the
            // button's release, so it is released by hand.
            mouse.release(MouseButton::Left);
            *zone = Interaction::None;
        }
    }
}

/// Reads the addon folder again when the player comes back to the window while
/// the addon tab, and its Refresh button, are not shown.
fn look_for_addons(
    mut focus: MessageReader<WindowFocused>,
    mut launcher: ResMut<Launcher>,
    install: Option<Res<viewer::SharedInstall>>,
) {
    if focus.read().filter(|f| f.focused).count() > 0 && !shows_addons(launcher.addons.as_ref()) {
        launcher.addons(install.as_deref(), None);
    }
}

fn take_answers(mut launcher: ResMut<Launcher>) {
    let answers: Vec<Answer> = launcher
        .answers
        .get_mut()
        .map(|a| a.try_iter().collect())
        .unwrap_or_default();
    for answer in answers {
        match answer {
            Answer::Checked(found) => {
                launcher.checking = false;
                match found {
                    Ok(found) => {
                        launcher.release = Some(found.release);
                        launcher.changes = Some(found.changes);
                    }
                    Err(text) => launcher.said = Some(Line { text, bad: true }),
                }
            }
            Answer::Installed(tag, done) => {
                launcher.installing = None;
                launcher.said = Some(match done {
                    Ok(()) => Line {
                        text: format!("{tag} is ready. Play now starts it."),
                        bad: false,
                    },
                    Err(text) => Line { text, bad: true },
                });
                launcher.read_builds();
            }
            Answer::Addons(catalog, error) => {
                launcher.addons_busy = false;
                launcher.addons = Some(catalog);
                launcher.addons_error = error;
            }
        }
        launcher.dirty = true;
    }
}

#[derive(Component, Clone)]
enum Press {
    Play,
    Check,
    Update,
    /// Play starts this downloaded build, or this copy for none.
    Choose(Option<String>),
    Show(Tab),
    Addon(String, bool),
    AddonFolder,
    ReadAddons,
}

/// Gives the launcher's window to the menu focus, and changes the tab.
#[allow(clippy::too_many_arguments)]
fn use_pad(
    mut launcher: ResMut<Launcher>,
    mut windows: ResMut<MenuWindows>,
    mut targets: ResMut<MenuTargets>,
    mut focus: ResMut<MenuFocus>,
    mut presses: MessageReader<MenuPress>,
    mut updates: ResMut<WinitSettings>,
    screen: Query<&Window, With<PrimaryWindow>>,
    pads: Query<(), With<Gamepad>>,
) {
    let wait = if pads.is_empty() {
        WITHOUT_PAD
    } else {
        WITH_PAD
    };
    let mode = UpdateMode::reactive(wait);
    if updates.focused_mode != mode {
        updates.focused_mode = mode;
    }

    // Gamepads also report to a window in the background. The player's
    // buttons are meant for another program then.
    if screen.single().is_ok_and(|w| w.focused) {
        windows.open(OpenWindow::new(FRAME).closer(Closer::Never));
        let traits = WindowTraits {
            has_tabs: shows_addons(launcher.addons.as_ref()),
            ..default()
        };
        targets.set_traits(FRAME, traits);
    } else {
        windows.close(FRAME);
    }

    for press in presses.read().filter(|p| p.is_for(FRAME)) {
        let MenuAct::Tab(by) = press.act else {
            continue;
        };
        if let Some(tab) = tab_beside(launcher.tab(), by, shows_addons(launcher.addons.as_ref())) {
            launcher.tab = tab;
            launcher.dirty = true;
            focus.go_to(TargetKey {
                window: FRAME.into(),
                id: tab_id(tab),
            });
        }
    }
}

/// The tab that LB (-1) or RB (1) leads to, if there is another one.
fn tab_beside(shown: Tab, by: i32, has_addons: bool) -> Option<Tab> {
    let to = if by < 0 { Tab::Changelog } else { Tab::Addons };
    (has_addons && to != shown).then_some(to)
}

fn press(
    mut launcher: ResMut<Launcher>,
    install: Option<Res<viewer::SharedInstall>>,
    buttons: Query<(&Interaction, &Press), Changed<Interaction>>,
    mut exit: MessageWriter<AppExit>,
) {
    let pressed: Vec<Press> = buttons
        .iter()
        .filter(|(i, _)| **i == Interaction::Pressed)
        .map(|(_, p)| p.clone())
        .collect();
    for press in pressed {
        match press {
            Press::Play => match chosen_program(&launcher) {
                Ok(start) => {
                    if let Ok(mut play) = PLAY.lock() {
                        *play = Some(start);
                    }
                    exit.write(AppExit::Success);
                }
                Err(text) => {
                    launcher.said = Some(Line { text, bad: true });
                    launcher.read_builds();
                }
            },
            Press::Check => launcher.check(),
            Press::Update => launcher.install(),
            Press::Choose(tag) => {
                let saved = launcher.builds.as_ref().map(|b| b.choose(tag.as_deref()));
                launcher.said = match saved {
                    Some(Err(e)) => Some(Line {
                        text: format!("The choice of build could not be saved: {e}"),
                        bad: true,
                    }),
                    _ => None,
                };
                launcher.read_builds();
            }
            Press::Show(tab) => {
                launcher.tab = tab;
                launcher.dirty = true;
            }
            Press::Addon(id, on) => launcher.addons(install.as_deref(), Some((id, on))),
            Press::ReadAddons => launcher.addons(install.as_deref(), None),
            Press::AddonFolder => {
                if let Some(Err(text)) = tor_vfs::overrides::default_dir().map(|d| open_folder(&d))
                {
                    launcher.addons_error = Some(text);
                    launcher.dirty = true;
                }
            }
        }
    }
}

fn chosen_program(launcher: &Launcher) -> Result<Start, String> {
    let start = match (&launcher.builds, &launcher.current) {
        (Some(builds), Some(tag)) => {
            let program = builds.program(tag);
            Start {
                folder: program.parent().map(Path::to_path_buf),
                program,
            }
        }
        _ => Start {
            program: std::env::current_exe()
                .map_err(|e| format!("This copy of OpenHero could not be found: {e}"))?,
            folder: None,
        },
    };
    if start.program.is_file() {
        Ok(start)
    } else {
        Err(format!("{} is missing.", start.program.display()))
    }
}

/// Opens `dir` in the desktop's file manager, making it first.
fn open_folder(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("The addon folder {} could not be made: {e}", dir.display()))?;
    let opener = match std::env::consts::OS {
        "windows" => "explorer",
        "macos" => "open",
        _ => "xdg-open",
    };
    let mut child = std::process::Command::new(opener)
        .arg(dir)
        .spawn()
        .map_err(|e| format!("{opener} could not open {}: {e}", dir.display()))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

#[derive(Component)]
struct Content;

/// The changelog or the addon list, whichever is shown.
#[derive(Component)]
struct TabList(Tab);

#[derive(Component)]
struct ProgressBar;

#[derive(Component)]
struct StatusText;

/// The scroll bar of the list.
#[derive(Component)]
struct ListBar;

/// The row with the tabs.
#[derive(Component)]
struct TabRow;

/// The border that a control without art has while the mouse is not on it.
#[derive(Component)]
struct Border(Color);

/// Where the list was before the page was drawn again.
#[derive(Default)]
struct Scrolled {
    at: ScrollPosition,
    /// What the scroll bar showed. It is none before the first layout.
    bar: Option<RetailScroll>,
}

/// What a button does, and what the menu focus knows about it.
struct Act {
    press: Press,
    on: bool,
    target: MenuTarget,
}

impl Act {
    fn new(press: Press) -> Self {
        let (id, list): (TargetId, &str) = match &press {
            Press::Play => ("play".into(), "play"),
            Press::Check => ("check".into(), "update"),
            Press::Update => ("update".into(), "update"),
            Press::Choose(tag) => (build_id(tag.as_deref()), "builds"),
            Press::Show(tab) => (tab_id(*tab), "tabs"),
            Press::AddonFolder => ("folder".into(), "tabs"),
            Press::ReadAddons => ("refresh".into(), "tabs"),
            Press::Addon(id, _) => (addon_id(id), "list"),
        };
        Self {
            press,
            on: true,
            target: MenuTarget::new(FRAME, id).in_list(list),
        }
    }

    /// Whether the button can be used now. The focus reaches it either way, so
    /// it stays on "Check again" during the check.
    fn when(mut self, on: bool) -> Self {
        self.on = on;
        self
    }

    /// Where the D-pad leads. The buttons are far apart, so the search alone
    /// would miss some.
    fn to(mut self, dir: Dir, id: TargetId) -> Self {
        self.target = self.target.neighbour(dir, Neighbour::To(id));
        self
    }
}

fn build_id(tag: Option<&str>) -> TargetId {
    TargetId::of("builds", tag.unwrap_or("this copy"))
}

fn tab_id(tab: Tab) -> TargetId {
    match tab {
        Tab::Changelog => "tabs/changelog".into(),
        Tab::Addons => "tabs/addons".into(),
    }
}

fn addon_id(id: &str) -> TargetId {
    TargetId::of("addons", id)
}

/// A line of text that the focus can go to, so that the list scrolls with the
/// D-pad.
fn line_target(id: TargetId) -> MenuTarget {
    MenuTarget::new(FRAME, id).in_list("list").no_click()
}

impl Launcher {
    /// Whether the update card lists the downloaded builds.
    fn lists_builds(&self) -> bool {
        self.installing.is_none() && !self.tags.is_empty()
    }

    /// Where Down leads from the update buttons.
    fn below_update(&self) -> TargetId {
        if self.lists_builds() {
            build_id(self.current.as_deref())
        } else {
            tab_id(self.tab())
        }
    }

    /// Where Up leads from the tabs.
    fn above_tabs(&self) -> TargetId {
        if self.lists_builds() {
            build_id(self.current.as_deref())
        } else {
            "check".into()
        }
    }

    /// The first line or button of the list.
    fn first_row(&self) -> Option<TargetId> {
        match self.tab() {
            Tab::Changelog => {
                let builds = self.changes.as_ref()?.as_ref().ok()?;
                Some(change_id(&builds.first()?.tag, 0))
            }
            Tab::Addons => {
                let catalog = self.addons.as_ref()?;
                match catalog.entries.first() {
                    Some(entry) => Some(addon_id(&entry.id)),
                    None => unplaced(catalog).next().map(|_| notice_id(0)),
                }
            }
        }
    }
}

/// A line of the changelog. The title of a build is its line 0.
fn change_id(tag: &str, line: usize) -> TargetId {
    TargetId::of(&format!("changes/{tag}"), line)
}

fn notice_id(n: usize) -> TargetId {
    TargetId::of("notices", n)
}

struct Fonts {
    plain: Option<Handle<Font>>,
    bold: Option<Handle<Font>>,
}

impl Fonts {
    fn text(&self, text: impl Into<String>, size: f32, tone: Color) -> impl Bundle {
        (
            Text::new(text),
            ui_theme::text_font(self.plain.as_ref(), size),
            TextColor(tone),
        )
    }

    fn heading(&self, text: impl Into<String>, size: f32, tone: Color) -> impl Bundle {
        (
            Text::new(text),
            ui_theme::text_font(self.bold.as_ref().or(self.plain.as_ref()), size),
            TextColor(tone),
        )
    }

    fn style(&self, scale: f32) -> Style {
        Style::new(scale, self.plain.clone(), self.bold.clone())
    }

    /// A button. One that cannot be used now is dimmed and does nothing.
    fn button(
        &self,
        to: &mut ChildSpawnerCommands,
        label: &str,
        kind: ButtonKind,
        scale: f32,
        act: Act,
    ) {
        let part = match kind {
            ButtonKind::Gold => Part::ButtonGold,
            ButtonKind::Danger => Part::ButtonRed,
            _ => Part::ButtonNotched,
        };
        let size = part.natural_size() * scale;
        let node = Node {
            min_width: Val::Px(size.x),
            height: Val::Px(size.y),
            padding: UiRect::horizontal(Val::Px(14.0 * scale)),
            ..plain_node()
        };
        let state = RetailControl {
            disabled: !act.on,
            // A button that cannot be used does not watch the mouse.
            pointer: (!act.on).then_some(PointerState::Up),
            ..default()
        };
        let mut button = widgets::button(to, &self.style(scale), node, part, label, state);
        plain_look(&mut button, kind, act.on);
        if act.on {
            button.insert((act.press, act.target));
        } else {
            button.insert(act.target.no_click());
        }
    }

    fn tab(&self, to: &mut ChildSpawnerCommands, label: &str, shown: bool, act: Act) {
        let node = Node {
            width: Val::Px(TAB_SIZE.x),
            height: Val::Px(TAB_SIZE.y),
            align_self: AlignSelf::FlexEnd,
            ..plain_node()
        };
        let state = RetailControl::selected(shown);
        let mut tab = widgets::tab(to, &self.style(1.0), node, Part::TabVendor, label, state);
        let kind = if shown {
            ButtonKind::Primary
        } else {
            ButtonKind::Ghost
        };
        plain_look(&mut tab, kind, true);
        tab.insert((act.press, act.target));
    }

    /// SWTOR's box for a group of controls.
    fn frame<'a>(&self, to: &'a mut ChildSpawnerCommands, node: Node) -> EntityCommands<'a> {
        let node = Node {
            border: UiRect::all(Val::Px(1.0)),
            border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
            ..node
        };
        let style = self.style(1.0);
        let mut frame = widgets::panel(to, &style, node, Part::ContentFrame, Look::Normal);
        frame.insert((
            BackgroundColor(ui_theme::CARD_BG),
            ui_theme::card_gradient(),
            BorderColor::all(ui_theme::BORDER_PANEL),
        ));
        frame
    }
}

/// The shape of a button or a tab. Its border and its round corners only show
/// without art.
fn plain_node() -> Node {
    Node {
        border: UiRect::all(Val::Px(1.0)),
        border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
        flex_shrink: 0.0,
        ..default()
    }
}

/// How a button or a tab looks without art. The shared controls take these
/// colours away once the art is there.
fn plain_look(made: &mut EntityCommands, kind: ButtonKind, on: bool) {
    let (fill, border, _) = ui_theme::button_colors(kind, on);
    made.insert((BackgroundColor(fill), BorderColor::all(border)));
    if on {
        made.insert((Border(border), ui_theme::button_gradient(kind)));
    }
}

/// Gives the box of a checkbox or a radio button a border for the time without
/// art. An empty box would hardly show without one.
fn outline_box(made: &mut EntityCommands, radius: f32) {
    made.queue(move |mut control: EntityWorldMut| {
        let inside: Vec<Entity> = control
            .get::<Children>()
            .map(|children| children.iter().collect())
            .unwrap_or_default();
        control.world_scope(|world| {
            for child in inside {
                if world.get::<RetailPiece>(child) != Some(&RetailPiece::Box) {
                    continue;
                }
                if let Some(mut node) = world.get_mut::<Node>(child) {
                    node.border = UiRect::all(Val::Px(1.0));
                    node.border_radius = ui_theme::radius(radius);
                }
                let border = ui_theme::BORDER_PANEL;
                world
                    .entity_mut(child)
                    .insert((BorderColor::all(border), Border(border)));
            }
        });
    });
}

fn row(gap: f32) -> Node {
    Node {
        width: Val::Percent(100.0),
        align_items: AlignItems::Center,
        column_gap: Val::Px(gap),
        flex_shrink: 0.0,
        ..default()
    }
}

/// Takes up the room between what is on the left and what is on the right.
fn spacer() -> Node {
    Node {
        flex_grow: 1.0,
        ..default()
    }
}

/// Draws the window's contents again after something changed.
fn draw(
    mut commands: Commands,
    mut launcher: ResMut<Launcher>,
    frames: Res<RustWindowFrames>,
    plain: Res<GameUiFont>,
    bold: Res<GameUiFontBold>,
    old: Query<Entity, With<Content>>,
    list: Query<(&ScrollPosition, &TabList)>,
    bars: Query<&RetailScroll, With<ListBar>>,
) {
    if !launcher.dirty {
        return;
    }
    launcher.dirty = false;
    let launcher = &*launcher;
    let fonts = Fonts {
        plain: plain.0.clone(),
        bold: bold.0.clone(),
    };
    // The same list stays where it was scrolled to. The other starts at its top.
    let scrolled = list
        .iter()
        .find(|(_, shown)| shown.0 == launcher.tab())
        .map(|(at, _)| Scrolled {
            at: at.clone(),
            bar: bars.iter().next().copied(),
        })
        .unwrap_or_default();
    for entity in &old {
        commands.entity(entity).despawn();
    }
    spawn_page(
        &mut commands,
        launcher,
        &fonts,
        scrolled,
        frames.content_z_index(FRAME),
    );
}

fn spawn_page(
    commands: &mut Commands,
    launcher: &Launcher,
    fonts: &Fonts,
    scrolled: Scrolled,
    z: i32,
) {
    commands
        .spawn((
            Content,
            Node {
                position_type: PositionType::Absolute,
                left: INSET.left,
                top: INSET.top,
                right: INSET.right,
                bottom: INSET.bottom,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(10.0),
                // The title bar already leaves most of the room at the top.
                padding: UiRect {
                    left: Val::Px(12.0),
                    top: Val::Px(4.0),
                    right: Val::Px(12.0),
                    bottom: Val::Px(12.0),
                },
                ..default()
            },
            // `clear_page` takes this away once the frame has its art.
            ui_theme::panel_gradient(),
            GlobalZIndex(z),
        ))
        .with_children(|page| {
            draw_play(page, launcher, fonts);
            draw_update(page, launcher, fonts);
            draw_tabs(page, launcher, fonts, scrolled);
        });
}

fn build_name(tag: Option<&str>) -> String {
    tag.map_or_else(
        || format!("this copy ({})", viewer::crash::build_hash()),
        str::to_string,
    )
}

fn draw_play(page: &mut ChildSpawnerCommands, launcher: &Launcher, fonts: &Fonts) {
    page.spawn(row(18.0)).with_children(|line| {
        let mut act = Act::new(Press::Play)
            .when(launcher.installing.is_none())
            .to(Dir::Up, "close".into())
            .to(Dir::Right, "check".into())
            .to(Dir::Down, "check".into());
        act.target = act.target.first().click("Play");
        fonts.button(line, "PLAY", ButtonKind::Gold, PLAY_SCALE, act);
        let text = if launcher.installing.is_some() {
            "You can play when the update is done.".to_string()
        } else {
            format!("Play starts {}.", build_name(launcher.current.as_deref()))
        };
        line.spawn(fonts.text(text, SIZE_HEADING, TEXT));
    });
}

fn draw_update(page: &mut ChildSpawnerCommands, launcher: &Launcher, fonts: &Fonts) {
    let idle = !launcher.checking && launcher.installing.is_none();
    let card = Node {
        width: Val::Percent(100.0),
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(8.0),
        padding: UiRect::all(Val::Px(12.0)),
        flex_shrink: 0.0,
        ..default()
    };
    fonts.frame(page, card).with_children(|card| {
        card.spawn(row(8.0)).with_children(|line| {
            line.spawn(fonts.heading("UPDATE", SIZE_HEADING, HEADING));
            line.spawn(spacer());
            fonts.button(
                line,
                "Check again",
                ButtonKind::Ghost,
                1.0,
                Act::new(Press::Check)
                    .when(idle)
                    .to(Dir::Up, "play".into())
                    .to(Dir::Left, "play".into())
                    .to(Dir::Down, launcher.below_update()),
            );
            if let Some(release) = &launcher.release
                && !launcher.up_to_date()
                && !launcher.from_source
            {
                let label = if launcher.tags.contains(&release.tag) {
                    format!("Use {}", release.tag)
                } else {
                    format!("Update to {}", release.tag)
                };
                fonts.button(
                    line,
                    &label,
                    ButtonKind::Primary,
                    1.0,
                    Act::new(Press::Update)
                        .when(idle)
                        .to(Dir::Up, "play".into())
                        .to(Dir::Down, launcher.below_update()),
                );
            }
        });
        let status = launcher.line();
        card.spawn((
            StatusText,
            fonts.text(
                status.text,
                SIZE_BODY,
                if status.bad { CANNOT_PAY } else { TEXT },
            ),
        ));
        if launcher.installing.is_some() {
            let bar = Node {
                width: Val::Percent(100.0),
                height: Val::Px(14.0),
                border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                flex_shrink: 0.0,
                ..default()
            };
            widgets::progress_bar(card, &fonts.style(1.0), bar, 0.0).insert(ProgressBar);
        } else if launcher.lists_builds() {
            card.spawn(row(18.0)).with_children(|line| {
                line.spawn(fonts.text("Play starts", SIZE_BODY, TEXT));
                let copies = launcher.tags.iter().map(|t| Some(t.as_str()));
                for tag in copies.chain([None]) {
                    let act = Act::new(Press::Choose(tag.map(str::to_string)))
                        .to(Dir::Up, "check".into())
                        .to(Dir::Down, tab_id(launcher.tab()));
                    let node = Node {
                        height: Val::Px(CHOICE_HEIGHT),
                        flex_shrink: 0.0,
                        ..default()
                    };
                    let state = RetailControl::selected(tag == launcher.current.as_deref());
                    let style = fonts.style(1.0);
                    let mut choice = widgets::radio(line, &style, node, &build_name(tag), state);
                    choice.insert((act.press, act.target));
                    outline_box(&mut choice, CHOICE_HEIGHT * 0.5);
                }
            });
        }
    });
}

fn draw_tabs(
    page: &mut ChildSpawnerCommands,
    launcher: &Launcher,
    fonts: &Fonts,
    scrolled: Scrolled,
) {
    // The tabs stand on the box that they belong to, without a gap. SWTOR's
    // tabs have no lower edge.
    page.spawn(Node {
        width: Val::Percent(100.0),
        flex_grow: 1.0,
        flex_basis: Val::Px(0.0),
        min_height: Val::Px(0.0),
        flex_direction: FlexDirection::Column,
        ..default()
    })
    .with_children(|below| {
        draw_tab_row(below, launcher, fonts);
        draw_list(below, launcher, fonts, scrolled);
    });
}

fn draw_tab_row(page: &mut ChildSpawnerCommands, launcher: &Launcher, fonts: &Fonts) {
    let node = Node {
        height: Val::Px(TAB_ROW),
        align_items: AlignItems::FlexStart,
        // The corner of the box stays free.
        padding: UiRect::left(Val::Px(6.0)),
        ..row(8.0)
    };
    page.spawn((TabRow, node)).with_children(|line| {
        let shown = launcher.tab();
        let act = |press: Press| {
            let act = Act::new(press).to(Dir::Up, launcher.above_tabs());
            match launcher.first_row() {
                Some(row) => act.to(Dir::Down, row),
                None => act,
            }
        };
        let mut tab = |label: &str, tab: Tab| {
            fonts.tab(line, label, tab == shown, act(Press::Show(tab)));
        };
        tab("CHANGELOG", Tab::Changelog);
        if !shows_addons(launcher.addons.as_ref()) {
            return;
        }
        tab("ADDONS", Tab::Addons);
        if shown != Tab::Addons {
            return;
        }
        if let Some(catalog) = &launcher.addons {
            let on = catalog.entries.iter().filter(|e| e.enabled).count();
            let text = format!("{on} of {} are on", catalog.entries.len());
            line.spawn(Node {
                height: Val::Px(Part::ButtonNotched.natural_size().y),
                align_items: AlignItems::Center,
                flex_shrink: 0.0,
                ..default()
            })
            .with_child(fonts.text(text, SIZE_BODY, TEXT));
        }
        line.spawn(spacer());
        fonts.button(
            line,
            "Open folder",
            ButtonKind::Ghost,
            1.0,
            act(Press::AddonFolder),
        );
        let read = act(Press::ReadAddons).when(launcher.addons.is_some());
        fonts.button(line, "Refresh", ButtonKind::Ghost, 1.0, read);
    });
}

fn draw_list(
    page: &mut ChildSpawnerCommands,
    launcher: &Launcher,
    fonts: &Fonts,
    scrolled: Scrolled,
) {
    let frame = Node {
        width: Val::Percent(100.0),
        flex_grow: 1.0,
        flex_basis: Val::Px(0.0),
        min_height: Val::Px(0.0),
        column_gap: Val::Px(PADDING),
        padding: UiRect::all(Val::Px(PADDING)),
        ..default()
    };
    fonts.frame(page, frame).with_children(|frame| {
        let list = (
            TabList(launcher.tab()),
            scrolled.at,
            Node {
                height: Val::Percent(100.0),
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_width: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                overflow: Overflow::scroll_y(),
                ..default()
            },
        );
        frame
            .spawn(list)
            .with_children(|list| draw_rows(list, launcher, fonts));
        let bar = scrolled.bar.unwrap_or(RetailScroll::FITS);
        let node = Node {
            display: bar_display(bar),
            width: Val::Px(BAR_WIDTH),
            height: Val::Percent(100.0),
            border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
            flex_shrink: 0.0,
            ..default()
        };
        widgets::scroll_bar(frame, &fonts.style(1.0), node, true, bar)
            .insert((ListBar, RelativeCursorPosition::default()));
    });
}

fn draw_rows(list: &mut ChildSpawnerCommands, launcher: &Launcher, fonts: &Fonts) {
    if launcher.tab() == Tab::Changelog {
        draw_changes(list, launcher, fonts);
        return;
    }
    if let Some(error) = &launcher.addons_error {
        list.spawn(fonts.text(error.as_str(), SIZE_BODY, CANNOT_PAY));
    }
    let Some(catalog) = &launcher.addons else {
        list.spawn(fonts.text(
            "The SWTOR folder could not be opened, so the addons cannot be listed.",
            SIZE_BODY,
            CANNOT_PAY,
        ));
        return;
    };
    if catalog.entries.is_empty() {
        list.spawn(fonts.text(
            "No addon could be read. The reasons are below.",
            SIZE_BODY,
            TEXT,
        ));
    }
    for entry in &catalog.entries {
        draw_addon(list, entry, fonts);
    }
    // An addon that was left out has no row, so its reason stands here.
    for (n, notice) in unplaced(catalog).enumerate() {
        list.spawn((
            fonts.text(notice, SIZE_SMALL, CANNOT_PAY),
            line_target(notice_id(n)),
        ));
    }
}

fn draw_changes(list: &mut ChildSpawnerCommands, launcher: &Launcher, fonts: &Fonts) {
    let builds = match &launcher.changes {
        Some(Ok(builds)) if !builds.is_empty() => builds,
        Some(Err(text)) => {
            list.spawn(fonts.text(text.as_str(), SIZE_BODY, CANNOT_PAY));
            return;
        }
        _ => {
            let text = if launcher.checking {
                "Loading the changelog."
            } else {
                "The changelog could not be loaded. Press Check again to try once more."
            };
            list.spawn(fonts.text(text, SIZE_BODY, TEXT));
            return;
        }
    };
    for (n, build) in builds.iter().enumerate() {
        if n > 0 {
            let line = Node {
                width: Val::Percent(100.0),
                height: Val::Px(1.0),
                flex_shrink: 0.0,
                ..default()
            };
            widgets::divider(list, &fonts.style(1.0), line, Part::DividerFade);
        }
        let mut title = format!("{} from {}", build.tag, build.day);
        if launcher.plays(build) {
            title.push_str(" (Play starts this build)");
        }
        list.spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(3.0),
            padding: UiRect::new(Val::Px(4.0), Val::Px(10.0), Val::Px(4.0), Val::Px(8.0)),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|about| {
            about.spawn((
                fonts.heading(title, SIZE_HEADING, HEADING),
                line_target(change_id(&build.tag, 0)),
            ));
            for (n, line) in build.lines.iter().enumerate() {
                about.spawn((
                    fonts.text(format!("- {line}"), SIZE_BODY, TEXT),
                    line_target(change_id(&build.tag, n + 1)),
                ));
            }
        });
    }
}

/// The notices that belong to no listed addon.
fn unplaced(catalog: &AddonCatalog) -> impl Iterator<Item = &str> {
    catalog
        .notices
        .iter()
        .filter(|n| !catalog.entries.iter().any(|e| e.notices.contains(n)))
        .map(String::as_str)
}

fn draw_addon(list: &mut ChildSpawnerCommands, entry: &AddonView, fonts: &Fonts) {
    list.spawn((
        Node {
            // SWTOR's row is 58 high. One with more text is higher.
            min_height: Val::Px(58.0),
            padding: UiRect::axes(Val::Px(10.0), Val::Px(7.0)),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
            ..row(10.0)
        },
        fonts.style(1.0).part(Part::ListRowWide),
        BackgroundColor(ui_theme::ROW_BG),
        BorderColor::all(ui_theme::BORDER_SUBTLE),
    ))
    .with_children(|line| {
        line.spawn(Node {
            flex_direction: FlexDirection::Column,
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_width: Val::Px(0.0),
            row_gap: Val::Px(2.0),
            ..default()
        })
        .with_children(|about| {
            let tone = if entry.enabled {
                TEXT_BRIGHT
            } else {
                ui_theme::TEXT_MUTED
            };
            about.spawn(fonts.text(entry.name.as_str(), SIZE_BODY, tone));
            about.spawn(fonts.text(
                format_metadata_line(entry),
                SIZE_SMALL,
                ui_theme::TEXT_MUTED,
            ));
            if !entry.description.trim().is_empty() {
                about.spawn(fonts.text(entry.description.as_str(), SIZE_SMALL, TEXT));
            }
            for notice in &entry.notices {
                about.spawn(fonts.text(notice.as_str(), SIZE_SMALL, CANNOT_PAY));
            }
        });
        let act = Act::new(Press::Addon(entry.id.clone(), !entry.enabled));
        let node = Node {
            width: Val::Px(SWITCH_WIDTH),
            height: Val::Px(CHOICE_HEIGHT),
            flex_shrink: 0.0,
            ..default()
        };
        let label = if entry.enabled { "ON" } else { "OFF" };
        let state = RetailControl::selected(entry.enabled);
        let mut switch = widgets::checkbox(line, &fonts.style(1.0), node, label, state);
        switch.insert((act.press, act.target));
        outline_box(&mut switch, ui_theme::RADIUS_SM);
    });
}

fn show_progress(
    launcher: Res<Launcher>,
    bars: Query<(), With<ProgressBar>>,
    mut pieces: Query<(&ChildOf, &RetailPiece, &mut Node)>,
    mut status: Query<&mut Text, With<StatusText>>,
) {
    let Some(release) = &launcher.installing else {
        return;
    };
    let bytes = launcher.progress.bytes.load(Ordering::Relaxed);
    let unpacking = launcher.progress.unpacking.load(Ordering::Acquire);
    let share = if unpacking {
        1.0
    } else {
        (bytes as f32 / release.size.max(1) as f32).min(1.0)
    };
    let width = Val::Percent(share * 100.0);
    // An empty bar would still show the ends of its art.
    let display = if share > 0.0 {
        Display::Flex
    } else {
        Display::None
    };
    for (child_of, piece, mut node) in &mut pieces {
        if *piece == RetailPiece::Fill
            && bars.contains(child_of.parent())
            && (node.width != width || node.display != display)
        {
            node.width = width;
            node.display = display;
        }
    }
    let line = if unpacking {
        format!("Checking and unpacking {}.", release.tag)
    } else {
        format!(
            "Downloading {}: {} of {} MB.",
            release.tag,
            bytes / 1_000_000,
            release.size / 1_000_000
        )
    };
    for mut text in &mut status {
        if text.0 != line {
            text.0.clone_from(&line);
        }
    }
}

/// Lights the border of the control under the mouse while there is no art. With
/// art the border is clear and stays so.
fn hover(
    changed: Query<(Entity, &Interaction, Option<&Children>), Changed<Interaction>>,
    mut borders: Query<(&Border, &mut BorderColor)>,
) {
    for (entity, interaction, children) in &changed {
        // The border of a checkbox is on the box inside it.
        let inside = children.into_iter().flatten().copied();
        for at in std::iter::once(entity).chain(inside) {
            let Ok((border, mut colour)) = borders.get_mut(at) else {
                continue;
            };
            if colour.top == Color::NONE {
                continue;
            }
            colour.set_if_neq(BorderColor::all(match interaction {
                Interaction::None => border.0,
                Interaction::Hovered => ui_theme::BORDER_HOVER,
                Interaction::Pressed => ui_theme::BORDER_GOLD,
            }));
        }
    }
}

/// Takes the page's own background away once the frame has its art, which has
/// a background of its own.
fn clear_page(
    frames: Query<&BackgroundColor, With<RustFrameRoot>>,
    mut pages: Query<&mut BackgroundGradient, With<Content>>,
) {
    if !frames.iter().any(|back| back.0 == Color::NONE) {
        return;
    }
    for mut page in &mut pages {
        if !page.0.is_empty() {
            page.0.clear();
        }
    }
}

/// The scroll bar is there only while there is something to scroll. Without it,
/// the lines of the list are as far from the right edge as from the left.
fn bar_display(bar: RetailScroll) -> Display {
    if bar.shown < 1.0 {
        Display::Flex
    } else {
        Display::None
    }
}

/// The most that a list can be scrolled, in logical pixels.
fn most_scroll(node: &ComputedNode) -> f32 {
    (node.content_size().y - node.size().y).max(0.0) * node.inverse_scale_factor()
}

/// The scroll bar for a list of this height in a window of that height, which
/// is scrolled by `at` of at most `most`.
fn bar_of(list: f32, window: f32, at: f32, most: f32) -> RetailScroll {
    RetailScroll {
        at: if most > 0.0 {
            (at / most).clamp(0.0, 1.0)
        } else {
            0.0
        },
        shown: window / list.max(window).max(1.0),
    }
}

/// Scrolls the list while the mouse holds its scroll bar.
fn drag_bar(
    mut held: Local<Option<f32>>,
    bars: Query<
        (
            &RelativeCursorPosition,
            &RetailScroll,
            &Interaction,
            &Children,
        ),
        With<ListBar>,
    >,
    pieces: Query<&Interaction, With<RetailPiece>>,
    mut lists: Query<(&mut ScrollPosition, &ComputedNode), With<TabList>>,
) {
    let pressed = bars.iter().find(|(_, _, track, inside)| {
        let thumb = inside
            .iter()
            .any(|child| pieces.get(child).is_ok_and(|i| *i == Interaction::Pressed));
        **track == Interaction::Pressed || thumb
    });
    let Some((cursor, bar, ..)) = pressed else {
        *held = None;
        return;
    };
    // The cursor's place goes from -0.5 to 0.5 over the track.
    let Some(y) = cursor.normalized.map(|at| at.y + 0.5) else {
        return;
    };
    let hold = *held.get_or_insert_with(|| bar.hold(y));
    let to = bar.dragged(hold, y);
    for (mut at, node) in &mut lists {
        let to = to * most_scroll(node);
        if at.y != to {
            at.y = to;
        }
    }
}

/// Moves the scroll bar to where the list is.
fn place_bar(
    lists: Query<(&ScrollPosition, &ComputedNode), With<TabList>>,
    mut bars: Query<(&mut RetailScroll, &mut Node), With<ListBar>>,
) {
    let Ok((at, node)) = lists.single() else {
        return;
    };
    // A list that was just drawn has no size yet.
    if node.size().y <= 0.0 {
        return;
    }
    let now = bar_of(
        node.content_size().y,
        node.size().y,
        at.y,
        most_scroll(node),
    );
    for (mut bar, mut place) in &mut bars {
        bar.set_if_neq(now);
        let display = bar_display(now);
        if place.display != display {
            place.display = display;
        }
    }
}

fn scroll(
    hand: MenuHand,
    mut asked: MessageReader<MenuScroll>,
    mut lists: Query<(&mut ScrollPosition, &ComputedNode), With<TabList>>,
) {
    for scroll in asked.read().filter(|s| s.window == *FRAME) {
        let ScrollBy::IntoView { by, .. } = &scroll.by else {
            continue;
        };
        if by.y == 0.0 {
            continue;
        }
        for (mut at, node) in &mut lists {
            let room = by.y.signum() * SCROLL_ROOM / node.inverse_scale_factor();
            at.y = scrolled_into_view(at.y, by.y + room, node);
        }
    }
    let wheel = hand.scroll();
    if wheel.delta.y == 0.0 {
        return;
    }
    let step = match wheel.unit {
        MouseScrollUnit::Line => wheel.delta.y * 40.0,
        MouseScrollUnit::Pixel => wheel.delta.y,
    };
    for (mut at, node) in &mut lists {
        at.y = (at.y - step).clamp(0.0, most_scroll(node));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, commit: &str) -> Release {
        Release {
            tag: tag.into(),
            published: "2026-12-27T23:36:16Z".into(),
            commit: commit.into(),
            url: String::new(),
            size: 163_008_734,
            sha256: String::new(),
        }
    }

    fn launcher() -> Launcher {
        let (send, answers) = mpsc::channel();
        Launcher {
            from_source: false,
            builds: None,
            tags: Vec::new(),
            current: None,
            release: None,
            changes: None,
            tab: Tab::Changelog,
            checking: false,
            installing: None,
            progress: Arc::default(),
            said: None,
            addons: None,
            addons_busy: false,
            addons_error: None,
            send,
            answers: Mutex::new(answers),
            dirty: false,
        }
    }

    #[test]
    fn the_status_line_follows_the_build_play_starts() {
        let mut l = launcher();
        l.release = Some(release("build-22", "0000000000000000"));
        assert!(!l.up_to_date());
        assert_eq!(
            l.line().text,
            "The newest build on GitHub is build-22 from 2026-12-27. The download is 163 MB."
        );
        l.tags = vec!["build-22".into()];
        assert!(l.line().text.contains("not selected"));
        l.current = Some("build-22".into());
        assert!(l.up_to_date());
        assert!(l.line().text.starts_with("You have the newest build"));
    }

    #[test]
    fn a_copy_built_from_source_has_no_updates() {
        let mut l = launcher();
        l.from_source = true;
        l.release = Some(release("build-22", "0000000000000000"));
        assert!(l.line().text.contains("updates are turned off"));
        l.install();
        assert!(l.installing.is_none());
    }

    #[test]
    fn an_update_and_a_failure_reach_the_window() {
        let mut app = App::new();
        app.insert_resource(launcher())
            .add_systems(Update, take_answers);
        let send = app.world().resource::<Launcher>().send.clone();
        app.world_mut().resource_mut::<Launcher>().installing = Some(release("build-22", ""));
        send.send(Answer::Installed("build-22".into(), Err("No room.".into())))
            .unwrap();
        app.update();
        let l = app.world().resource::<Launcher>();
        assert!(l.installing.is_none() && l.dirty);
        assert!(l.line().bad);
        assert_eq!(l.line().text, "No room.");
    }

    #[test]
    fn the_addon_tab_needs_an_addon_or_a_problem() {
        let mut l = launcher();
        l.tab = Tab::Addons;
        assert!(l.tab() == Tab::Addons);
        l.addons = Some(AddonCatalog::default());
        assert!(l.tab() == Tab::Changelog);
        let broken = "x: addon.txt: no `id` line".to_string();
        l.addons.as_mut().unwrap().notices.push(broken);
        assert!(l.tab() == Tab::Addons);
    }

    #[test]
    fn this_copy_is_the_program_without_a_downloaded_build() {
        let start = chosen_program(&launcher()).unwrap();
        assert_eq!(start.program, std::env::current_exe().unwrap());
        assert!(start.folder.is_none());
    }
    /// The launcher in its fullest state on one tab.
    fn full(tab: Tab) -> Launcher {
        let mut l = launcher();
        l.release = Some(release("build-22", "0000000000000000"));
        l.tags = vec!["build-21".into(), "build-20".into()];
        l.current = Some("build-21".into());
        let build = |tag: &str| Changes {
            tag: tag.into(),
            day: "2026-12-27".into(),
            commit: "0000000000000000".into(),
            lines: (0..12).map(|n| format!("Change {n}")).collect(),
        };
        l.changes = Some(Ok(vec![build("build-22"), build("build-21")]));
        let addon = |n: usize| AddonView {
            id: format!("addon{n}"),
            name: format!("Addon {n}"),
            version: "1.0".into(),
            author: "Someone".into(),
            description: "It changes something.".into(),
            format: Default::default(),
            affects: Default::default(),
            enabled: n == 0,
            live_reloadable: false,
            requires_restart: false,
            restart_required_pending: false,
            file_count: 1,
            node_override_count: 0,
            wem_override_count: 0,
            notices: Vec::new(),
        };
        l.addons = Some(AddonCatalog {
            entries: (0..8).map(addon).collect(),
            notices: vec!["x: addon.txt: no `id` line".into()],
            ..default()
        });
        l.tab = tab;
        l
    }

    #[test]
    fn the_dpad_reaches_every_button_and_line() {
        use crate::flash::window_frame::pad_tests::{assert_all_reached, laid_out};
        let mut updating = full(Tab::Changelog);
        updating.installing = updating.release.clone();
        let mut from_source = full(Tab::Changelog);
        from_source.from_source = true;
        (from_source.tags, from_source.current) = (Vec::new(), None);
        (from_source.addons, from_source.changes) = (Some(AddonCatalog::default()), None);
        let mut broken = full(Tab::Addons);
        broken.addons.as_mut().unwrap().entries.clear();
        for (name, l) in [
            ("the changelog", full(Tab::Changelog)),
            ("the addons", full(Tab::Addons)),
            ("an update", updating),
            ("a copy built from source", from_source),
            ("only a broken addon", broken),
        ] {
            let fonts = Fonts {
                plain: None,
                bold: None,
            };
            let parts = laid_out(SIZE.as_uvec2(), |commands| {
                spawn_page(commands, &l, &fonts, Scrolled::default(), 0);
            });
            let start = assert_all_reached(name, FRAME, &parts);
            assert_eq!(start, Some("play".into()), "{name}");
        }
    }

    /// Without the game there is no art, and every part of the page still has
    /// its place inside the window.
    #[test]
    fn the_page_fits_into_the_window() {
        use crate::flash::window_frame::pad_tests::drawn;
        for tab in [Tab::Changelog, Tab::Addons] {
            let l = full(tab);
            let fonts = Fonts {
                plain: None,
                bold: None,
            };
            let scrolled = Scrolled {
                bar: Some(RetailScroll {
                    at: 0.0,
                    shown: 0.5,
                }),
                ..default()
            };
            let mut app = drawn(SIZE.as_uvec2(), |commands| {
                spawn_page(commands, &l, &fonts, scrolled, 0);
            });
            let world = app.world_mut();
            let right = SIZE.x - 20.0;
            let mut controls = world.query_filtered::<(
                &ComputedNode,
                &bevy::ui::UiGlobalTransform,
            ), Or<(With<Press>, With<ListBar>)>>();
            let mut count = 0;
            for (node, at) in controls.iter(world) {
                let (middle, half) = (at.translation, node.size() * 0.5);
                assert!(half.min_element() > 0.0);
                assert!(middle.x - half.x >= 18.0 && middle.x + half.x <= right);
                count += 1;
            }
            assert!(count > 5);
            let mut lists = world.query_filtered::<&ComputedNode, With<TabList>>();
            let list = lists.single(world).unwrap();
            assert!(list.size().y >= 200.0, "the list is {} high", list.size().y);
            assert!(list.content_size().y > list.size().y, "there is more");

            // The tabs stand on the upper edge of the list's box.
            let (row, node, at) = world
                .query_filtered::<(Entity, &ComputedNode, &bevy::ui::UiGlobalTransform), With<TabRow>>()
                .single(world)
                .unwrap();
            let under = at.translation.y + node.size().y * 0.5;
            let first = world.get::<Children>(row).unwrap()[0];
            let list = world
                .query_filtered::<Entity, With<TabList>>()
                .single(world)
                .unwrap();
            let frame = world.get::<ChildOf>(list).unwrap().parent();
            let edge = |at: Entity, side: f32| {
                let node = world.get::<ComputedNode>(at).unwrap();
                let place = world.get::<bevy::ui::UiGlobalTransform>(at).unwrap();
                place.translation.y + node.size().y * side
            };
            assert!((edge(first, 0.5) - under).abs() <= 1.0);
            assert!((edge(frame, -0.5) - under).abs() <= 1.0);
        }
    }

    #[test]
    fn the_progress_bar_follows_the_download() {
        let mut l = full(Tab::Changelog);
        l.installing = l.release.clone();
        let size = release("", "").size;
        l.progress.bytes.store(size / 2, Ordering::Relaxed);
        let fonts = Fonts {
            plain: None,
            bold: None,
        };
        let mut app = App::new();
        spawn_page(
            &mut app.world_mut().commands(),
            &l,
            &fonts,
            Scrolled::default(),
            0,
        );
        app.world_mut().flush();
        app.insert_resource(l).add_systems(Update, show_progress);
        app.update();
        let mut pieces = app.world_mut().query::<(&RetailPiece, &Node)>();
        let fill = pieces
            .iter(app.world())
            .find(|(piece, _)| **piece == RetailPiece::Fill);
        let (_, node) = fill.expect("there is a bar");
        assert_eq!(node.display, Display::Flex);
        let Val::Percent(width) = node.width else {
            panic!("{:?}", node.width);
        };
        assert!((width - 50.0).abs() < 0.1, "{width}");
    }

    #[test]
    fn the_scroll_bar_follows_the_list_and_the_mouse() {
        let bar = bar_of(400.0, 100.0, 150.0, 300.0);
        assert_eq!((bar.at, bar.shown), (0.5, 0.25));
        // The thumb goes from 0.375 to 0.625. Taking it does not move the list.
        let held = bar.hold(0.4);
        assert!((bar.dragged(held, 0.4) - 0.5).abs() < 0.001);
        assert_eq!(bar.dragged(held, 2.0), 1.0);
        assert_eq!(bar.dragged(held, -1.0), 0.0);
        // A press beside the thumb brings its middle there.
        let held = bar.hold(0.9);
        assert!((held - 0.125).abs() < 0.001);
        let short = bar_of(50.0, 100.0, 0.0, 0.0);
        assert_eq!(bar_display(short), Display::None);
        assert_eq!(short.dragged(0.5, 0.9), 0.0);
    }

    #[test]
    fn a_button_that_cannot_be_used_keeps_the_focus_and_does_nothing() {
        use crate::flash::window_frame::pad_tests::laid_out;
        let mut l = full(Tab::Changelog);
        l.checking = true;
        let fonts = Fonts {
            plain: None,
            bold: None,
        };
        let parts = laid_out(SIZE.as_uvec2(), |commands| {
            spawn_page(commands, &l, &fonts, Scrolled::default(), 0);
        });
        let click = |id: &str| {
            let id = TargetId::from(id);
            let part = parts.iter().find(|p| p.target.key.id == id);
            part.expect("it is there").target.actions.click.is_some()
        };
        assert!(click("play") && !click("check"));
    }

    #[test]
    fn the_launcher_has_the_saved_gamepad_settings() {
        let saved = input::options::GamepadMenus {
            enabled: false,
            swap_a_and_b: true,
            repeat_speed: 20.0,
            ..Default::default()
        };
        let used = pad_settings(&saved);
        assert!(used.enabled && used.swap_a_and_b);
        assert_eq!(used.repeat_speed, 20.0);
    }

    #[test]
    fn the_bumpers_change_the_tab() {
        let to = |shown, by, has| tab_beside(shown, by, has);
        assert!(to(Tab::Changelog, 1, true) == Some(Tab::Addons));
        assert!(to(Tab::Addons, -1, true) == Some(Tab::Changelog));
        assert!(to(Tab::Addons, 1, true).is_none());
        assert!(to(Tab::Changelog, 1, false).is_none(), "there is one tab");
    }

    /// The launcher's part of the menu focus, without a screen.
    fn pad_app() -> (App, Entity) {
        use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
        let mut app = App::new();
        app.init_resource::<AccumulatedMouseMotion>()
            .init_resource::<AccumulatedMouseScroll>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<Time<Real>>()
            .init_resource::<UiScale>()
            .insert_resource(WinitSettings::desktop_app())
            .insert_resource(full(Tab::Changelog))
            .add_message::<AppExit>()
            .add_plugins(MenuFocusPlugin)
            .add_systems(Update, use_pad);
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        let pad = app.world_mut().spawn(Gamepad::default()).id();
        app.update();
        app.update();
        (app, pad)
    }

    fn tap(app: &mut App, pad: Entity, button: GamepadButton) {
        for down in [true, false] {
            let mut pad = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
            let buttons = pad.digital_mut();
            buttons.clear();
            if down {
                buttons.press(button);
            } else {
                buttons.release(button);
            }
            app.update();
        }
        let mut pad = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
        pad.digital_mut().clear();
        app.update();
    }

    /// This also runs every system of the menu focus with no more resources
    /// than the launcher has.
    #[test]
    fn b_and_start_leave_the_launcher_open() {
        let (mut app, pad) = pad_app();
        for button in [
            GamepadButton::Select,
            GamepadButton::East,
            GamepadButton::Start,
            GamepadButton::East,
        ] {
            tap(&mut app, pad, button);
        }
        assert!(app.world().resource::<MenuWindows>().is_open(FRAME));
        assert!(app.world().resource::<Messages<AppExit>>().is_empty());
        tap(&mut app, pad, GamepadButton::RightTrigger);
        assert!(app.world().resource::<Launcher>().tab == Tab::Addons);
    }

    #[test]
    fn the_hint_bar_is_in_the_launcher_too() {
        let (mut app, pad) = pad_app();
        tap(&mut app, pad, GamepadButton::Select);
        let mut texts = app.world_mut().query::<&Text>();
        let words: Vec<&str> = texts.iter(app.world()).map(|t| t.0.as_str()).collect();
        assert!(words.contains(&"Tabs"), "{words:?}");
        assert!(!words.contains(&"Close"), "B does nothing here: {words:?}");
    }

    #[test]
    fn a_launcher_in_the_background_ignores_the_gamepad() {
        let (mut app, pad) = pad_app();
        let mut windows = app.world_mut().query::<&mut Window>();
        windows.single_mut(app.world_mut()).unwrap().focused = false;
        app.update();
        app.update();
        assert!(!app.world().resource::<MenuWindows>().is_open(FRAME));
        tap(&mut app, pad, GamepadButton::RightTrigger);
        assert!(app.world().resource::<Launcher>().tab == Tab::Changelog);
    }
}
