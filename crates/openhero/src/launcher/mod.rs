//! The launcher (`--launcher`): a small window in SWTOR's own window frame
//! that starts the game, downloads the newest build from GitHub, lists what is
//! new in it and turns addons on and off.
//!
//! The launcher is an app of its own. It loads no HUD movie and no area. Play
//! closes it and starts the chosen build as a new program, because Bevy's
//! event loop cannot run twice in one.

mod builds;
mod sha256;

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use bevy::input::mouse::{AccumulatedMouseScroll, MouseScrollUnit};
use bevy::prelude::*;
use bevy::render::RenderPlugin;
use bevy::render::settings::{Backends, RenderCreation, WgpuSettings};
use bevy::window::{CompositeAlphaMode, PrimaryWindow, WindowFocused};
use bevy::winit::{UpdateMode, WinitSettings};

use crate::addon_runtime::{AddonCatalog, AddonView, catalog_of};
use crate::flash::preferences_ui::addons_page::format_metadata_line;
use crate::flash::ui_theme::{self, ButtonKind};
use crate::flash::window_frame::{
    RustFrameAnchor, RustFrameChrome, RustFrameDragZone, RustFrameSpec, RustWindowFrames,
    sync_rust_window_frames,
};
use crate::flash::{GameUiFont, GameUiFontBold, StandaloneFramePlugin};
use builds::{Builds, Changes, Found, Progress, Release};

/// The argument that opens the launcher.
pub(crate) const FLAG: &str = "--launcher";

const FRAME: &str = "openhero_launcher";
const SIZE: Vec2 = Vec2::new(760.0, 660.0);

/// The frame's inner edges, as `docs/DOCKED-BEVY-PANELS.md` gives them.
const INSET: UiRect = UiRect {
    left: Val::Px(18.0),
    top: Val::Px(62.0),
    right: Val::Px(26.0),
    bottom: Val::Px(46.0),
};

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
    .add_plugins((StandaloneFramePlugin, crate::window_brand::WindowBrandPlugin))
    .insert_resource(ClearColor(if see_through {
        Color::NONE
    } else {
        Color::srgb(0.008, 0.02, 0.036)
    }))
    // Drawn when something happens, and often enough for the progress bar.
    .insert_resource(WinitSettings {
        focused_mode: UpdateMode::reactive(Duration::from_millis(100)),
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
                press,
                draw,
                show_progress,
                hover,
                scroll,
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

/// A button's border while the mouse is not on it.
#[derive(Component)]
struct Border(Color);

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

    /// A button. One with no `press` is dimmed and does nothing.
    fn button(
        &self,
        to: &mut ChildSpawnerCommands,
        label: &str,
        kind: ButtonKind,
        size: f32,
        press: Option<Press>,
    ) {
        let (fill, border, tone) = ui_theme::button_colors(kind, press.is_some());
        let mut button = to.spawn((
            Node {
                padding: UiRect::axes(Val::Px(size), Val::Px(size * 0.45)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(fill),
            BorderColor::all(border),
        ));
        if let Some(press) = press {
            button.insert((
                Button,
                press,
                Border(border),
                ui_theme::button_gradient(kind),
            ));
        }
        button.with_child(self.text(label, size, tone));
    }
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

fn card() -> impl Bundle {
    (
        Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(8.0),
            padding: UiRect::all(Val::Px(12.0)),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
            flex_shrink: 0.0,
            ..default()
        },
        BackgroundColor(ui_theme::CARD_BG),
        ui_theme::card_gradient(),
        BorderColor::all(ui_theme::BORDER_PANEL),
    )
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
        .map(|(at, _)| at.clone())
        .unwrap_or_default();
    for entity in &old {
        commands.entity(entity).despawn();
    }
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
                padding: UiRect::all(Val::Px(12.0)),
                ..default()
            },
            ui_theme::panel_gradient(),
            GlobalZIndex(frames.content_z_index(FRAME)),
        ))
        .with_children(|page| {
            draw_play(page, launcher, &fonts);
            draw_update(page, launcher, &fonts);
            draw_tabs(page, launcher, &fonts, scrolled);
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
        let press = launcher.installing.is_none().then_some(Press::Play);
        fonts.button(line, "PLAY", ButtonKind::Gold, 30.0, press);
        let text = if launcher.installing.is_some() {
            "You can play when the update is done.".to_string()
        } else {
            format!("Play starts {}.", build_name(launcher.current.as_deref()))
        };
        line.spawn(fonts.text(text, 15.0, ui_theme::TEXT_PRIMARY));
    });
}

fn draw_update(page: &mut ChildSpawnerCommands, launcher: &Launcher, fonts: &Fonts) {
    let idle = !launcher.checking && launcher.installing.is_none();
    page.spawn(card()).with_children(|card| {
        card.spawn(row(8.0)).with_children(|line| {
            line.spawn(fonts.heading("UPDATE", 16.0, ui_theme::TEXT_HEADER_GOLD));
            line.spawn(spacer());
            fonts.button(
                line,
                "Check again",
                ButtonKind::Ghost,
                13.0,
                idle.then_some(Press::Check),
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
                    13.0,
                    idle.then_some(Press::Update),
                );
            }
        });
        let status = launcher.line();
        card.spawn((
            StatusText,
            fonts.text(
                status.text,
                13.5,
                if status.bad {
                    ui_theme::TEXT_DANGER
                } else {
                    ui_theme::TEXT_COUNT
                },
            ),
        ));
        if launcher.installing.is_some() {
            card.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(8.0),
                    border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                    ..default()
                },
                BackgroundColor(ui_theme::INPUT_BG),
            ))
            .with_child((
                ProgressBar,
                Node {
                    width: Val::Percent(0.0),
                    height: Val::Percent(100.0),
                    border_radius: ui_theme::radius(ui_theme::RADIUS_SM),
                    ..default()
                },
                BackgroundColor(ui_theme::BORDER_ACCENT),
            ));
        } else if !launcher.tags.is_empty() {
            card.spawn(row(8.0)).with_children(|line| {
                line.spawn(fonts.text("Play starts", 13.0, ui_theme::TEXT_MUTED));
                let copies = launcher.tags.iter().map(|t| Some(t.as_str()));
                for tag in copies.chain([None]) {
                    let kind = if tag == launcher.current.as_deref() {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Ghost
                    };
                    let press = Press::Choose(tag.map(str::to_string));
                    fonts.button(line, &build_name(tag), kind, 12.5, Some(press));
                }
            });
        }
    });
}

fn draw_tabs(
    page: &mut ChildSpawnerCommands,
    launcher: &Launcher,
    fonts: &Fonts,
    scrolled: ScrollPosition,
) {
    page.spawn(row(8.0)).with_children(|line| {
        let shown = launcher.tab();
        let mut tab = |label: &str, tab: Tab| {
            let kind = if tab == shown {
                ButtonKind::Primary
            } else {
                ButtonKind::Ghost
            };
            fonts.button(line, label, kind, 14.0, Some(Press::Show(tab)));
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
            line.spawn(fonts.text(
                format!("{on} of {} are on", catalog.entries.len()),
                13.0,
                ui_theme::TEXT_MUTED,
            ));
        }
        line.spawn(spacer());
        fonts.button(
            line,
            "Open folder",
            ButtonKind::Ghost,
            13.0,
            Some(Press::AddonFolder),
        );
        let read = launcher.addons.is_some().then_some(Press::ReadAddons);
        fonts.button(line, "Refresh", ButtonKind::Ghost, 13.0, read);
    });
    if launcher.tab() == Tab::Addons
        && let Some(error) = &launcher.addons_error
    {
        page.spawn(fonts.text(error.as_str(), 13.0, ui_theme::TEXT_DANGER));
    }
    page.spawn((
        TabList(launcher.tab()),
        scrolled,
        Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_height: Val::Px(0.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(6.0),
            overflow: Overflow::scroll_y(),
            ..default()
        },
    ))
    .with_children(|list| {
        if launcher.tab() == Tab::Changelog {
            draw_changes(list, launcher, fonts);
            return;
        }
        let Some(catalog) = &launcher.addons else {
            list.spawn(fonts.text(
                "The SWTOR folder could not be opened, so the addons cannot be listed.",
                13.5,
                ui_theme::TEXT_DANGER,
            ));
            return;
        };
        if catalog.entries.is_empty() {
            list.spawn(fonts.text(
                "No addon could be read. The reasons are below.",
                13.5,
                ui_theme::TEXT_COUNT,
            ));
        }
        for entry in &catalog.entries {
            draw_addon(list, entry, fonts);
        }
        // An addon that was left out has no row, so its reason stands here.
        for notice in unplaced(catalog) {
            list.spawn(fonts.text(notice, 12.0, ui_theme::TEXT_DANGER));
        }
    });
}

fn draw_changes(list: &mut ChildSpawnerCommands, launcher: &Launcher, fonts: &Fonts) {
    let builds = match &launcher.changes {
        Some(Ok(builds)) if !builds.is_empty() => builds,
        Some(Err(text)) => {
            list.spawn(fonts.text(text.as_str(), 13.5, ui_theme::TEXT_DANGER));
            return;
        }
        _ => {
            let text = if launcher.checking {
                "Loading the changelog."
            } else {
                "The changelog could not be loaded. Press Check again to try once more."
            };
            list.spawn(fonts.text(text, 13.5, ui_theme::TEXT_COUNT));
            return;
        }
    };
    for build in builds {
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
            about.spawn(fonts.heading(title, 14.5, ui_theme::TEXT_HEADER_CYAN));
            for line in &build.lines {
                about.spawn(fonts.text(format!("- {line}"), 13.0, ui_theme::TEXT_COUNT));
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
            padding: UiRect::axes(Val::Px(10.0), Val::Px(7.0)),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: ui_theme::radius(ui_theme::RADIUS_MD),
            ..row(10.0)
        },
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
                ui_theme::TEXT_PRIMARY
            } else {
                ui_theme::TEXT_MUTED
            };
            about.spawn(fonts.text(entry.name.as_str(), 14.5, tone));
            about.spawn(fonts.text(format_metadata_line(entry), 12.0, ui_theme::TEXT_MUTED));
            if !entry.description.trim().is_empty() {
                about.spawn(fonts.text(entry.description.as_str(), 12.5, ui_theme::TEXT_COUNT));
            }
            for notice in &entry.notices {
                about.spawn(fonts.text(notice.as_str(), 12.0, ui_theme::TEXT_DANGER));
            }
        });
        let (label, kind) = if entry.enabled {
            ("ON", ButtonKind::Primary)
        } else {
            ("OFF", ButtonKind::Ghost)
        };
        let press = Press::Addon(entry.id.clone(), !entry.enabled);
        fonts.button(line, label, kind, 13.0, Some(press));
    });
}

fn show_progress(
    launcher: Res<Launcher>,
    mut bars: Query<&mut Node, With<ProgressBar>>,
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
    for mut bar in &mut bars {
        let width = Val::Percent(share * 100.0);
        if bar.width != width {
            bar.width = width;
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

fn hover(mut buttons: Query<(&Interaction, &Border, &mut BorderColor), Changed<Interaction>>) {
    for (interaction, border, mut colour) in &mut buttons {
        *colour = BorderColor::all(match interaction {
            Interaction::None => border.0,
            _ => ui_theme::BORDER_HOVER,
        });
    }
}

fn scroll(
    wheel: Res<AccumulatedMouseScroll>,
    mut lists: Query<(&mut ScrollPosition, &ComputedNode), With<TabList>>,
) {
    if wheel.delta.y == 0.0 {
        return;
    }
    let step = match wheel.unit {
        MouseScrollUnit::Line => wheel.delta.y * 40.0,
        MouseScrollUnit::Pixel => wheel.delta.y,
    };
    for (mut at, node) in &mut lists {
        let most = (node.content_size().y - node.size().y).max(0.0) * node.inverse_scale_factor();
        at.y = (at.y - step).clamp(0.0, most);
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
}
