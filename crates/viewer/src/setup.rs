//! First-run and `--setup` SWTOR install folder picker.
//!
//! Adapted from KJK (`kjk-engine/kjk`, MIT).
//!
//! Draws a standalone Bevy UI screen before any game data is loaded, lets the
//! player choose their Star Wars: The Old Republic folder with the platform's
//! native file dialog (`rfd`), validates that `.tor` archives exist there,
//! saves the path to `<settings_dir>/install.txt`, and restarts OpenHero.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::prelude::*;

const INSTALL_FILE: &str = "install.txt";

const BACKGROUND: Color = Color::srgb(0.035, 0.045, 0.06);
const PANEL: Color = Color::srgb(0.07, 0.085, 0.11);
const EDGE: Color = Color::srgb(0.16, 0.19, 0.24);
const ACCENT: Color = Color::srgb(0.36, 0.66, 0.92);
const TEXT: Color = Color::srgb(0.9, 0.92, 0.95);
const DIM: Color = Color::srgb(0.55, 0.6, 0.67);
const FOUND: Color = Color::srgb(0.45, 0.82, 0.52);
const MISSING: Color = Color::srgb(0.95, 0.68, 0.3);
const REFUSED: Color = Color::srgb(0.95, 0.45, 0.42);

static FINISHED: AtomicBool = AtomicBool::new(false);

fn install_path_file() -> Option<PathBuf> {
    input::settings_dir().map(|dir| dir.join(INSTALL_FILE))
}

fn has_tor_archives(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("tor"))
        })
    })
}

/// Validates that `path` is a SWTOR install root (containing `Assets/*.tor`)
/// or an `Assets` folder directly. Returns the normalized root path.
pub fn validate_install(path: &Path) -> Result<PathBuf, String> {
    if !path.is_dir() {
        return Err("Folder does not exist.".into());
    }
    let assets = path.join("Assets");
    if assets.is_dir() && has_tor_archives(&assets) {
        return Ok(path.to_path_buf());
    }
    if has_tor_archives(path) {
        if path
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("Assets"))
            && let Some(parent) = path.parent()
        {
            return Ok(parent.to_path_buf());
        }
        return Ok(path.to_path_buf());
    }
    Err("No .tor archives found in this folder or its Assets subfolder.".into())
}

/// Returns the saved SWTOR install folder if it is still valid on disk.
pub fn saved_game_dir() -> Option<PathBuf> {
    let text = std::fs::read_to_string(install_path_file()?).ok()?;
    let line = text.lines().next()?.trim();
    if line.is_empty() {
        return None;
    }
    validate_install(Path::new(line)).ok()
}

/// Saves `path` atomically to `<settings_dir>/install.txt`.
pub fn save_game_dir(path: &Path) -> std::io::Result<()> {
    let Some(file) = install_path_file() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no settings directory available",
        ));
    };
    store::write_atomically(&file, format!("{}\n", path.display()).as_bytes())
}

/// If `OPENHERO_GAME_DIR` is not set in the environment and a valid saved path
/// exists in `install.txt`, sets `OPENHERO_GAME_DIR` for this process.
///
/// Must be called early in `main` before spawning background threads.
pub fn apply_saved_game_dir() {
    if std::env::var_os("OPENHERO_GAME_DIR").is_some() {
        return;
    }
    if let Some(dir) = saved_game_dir() {
        // SAFETY: called once at startup before any worker threads exist.
        unsafe {
            std::env::set_var("OPENHERO_GAME_DIR", dir);
        }
    }
}

/// Whether the setup screen finished and requested a restart.
pub fn finished() -> bool {
    FINISHED.load(Ordering::Acquire)
}

/// Restarts the current executable without `--setup`.
pub fn restart() -> std::io::Error {
    let program = match std::env::current_exe() {
        Ok(program) => program,
        Err(error) => return error,
    };
    let args: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| a != "--setup")
        .collect();
    let mut command = std::process::Command::new(program);
    command.args(args);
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

/// Standalone Bevy plugin that shows the SWTOR install folder picker.
pub struct SetupPlugin;

impl Plugin for SetupPlugin {
    fn build(&self, app: &mut App) {
        let initial = std::env::var_os("OPENHERO_GAME_DIR")
            .map(PathBuf::from)
            .or_else(saved_game_dir);
        let status = match &initial {
            Some(path) => match validate_install(path) {
                Ok(valid) => Status::Valid(valid),
                Err(reason) => Status::Invalid(path.clone(), reason),
            },
            None => Status::Missing,
        };
        app.insert_resource(ClearColor(BACKGROUND))
            .insert_resource(SetupState {
                status,
                dirty: true,
            })
            .add_systems(Startup, spawn_setup_ui)
            .add_systems(Update, (handle_buttons, handle_keys, sync_status).chain());
    }
}

#[derive(Clone, Debug)]
enum Status {
    Missing,
    Valid(PathBuf),
    Invalid(PathBuf, String),
}

#[derive(Resource)]
struct SetupState {
    status: Status,
    dirty: bool,
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum SetupButton {
    Choose,
    Continue,
    Quit,
}

#[derive(Component)]
struct StatusText;

#[derive(Component)]
struct PathText;

fn spawn_setup_ui(mut commands: Commands) {
    commands.spawn(Camera2d);
    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(BACKGROUND),
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    width: Val::Px(640.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(16.0),
                    padding: UiRect::all(Val::Px(28.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(PANEL),
                BorderColor::all(EDGE),
            ))
            .with_children(|card| {
                card.spawn((
                    Text::new("OpenHero Setup"),
                    TextFont {
                        font_size: FontSize::Px(28.0),
                        ..default()
                    },
                    TextColor(TEXT),
                ));
                card.spawn((
                    Text::new(
                        "Choose your Star Wars: The Old Republic installation folder. OpenHero reads the .tor archives in place without copying them.",
                    ),
                    TextFont {
                        font_size: FontSize::Px(16.0),
                        ..default()
                    },
                    TextColor(DIM),
                ));
                card.spawn((
                    PathText,
                    Text::new(""),
                    TextFont {
                        font_size: FontSize::Px(15.0),
                        ..default()
                    },
                    TextColor(TEXT),
                ));
                card.spawn((
                    StatusText,
                    Text::new(""),
                    TextFont {
                        font_size: FontSize::Px(15.0),
                        ..default()
                    },
                    TextColor(MISSING),
                ));
                card.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px(12.0),
                    margin: UiRect::top(Val::Px(8.0)),
                    ..default()
                })
                .with_children(|row| {
                    spawn_button(row, "Choose Folder...", SetupButton::Choose, ACCENT);
                    spawn_button(row, "Save and Continue", SetupButton::Continue, FOUND);
                    spawn_button(row, "Quit", SetupButton::Quit, EDGE);
                });
            });
        });
}

fn spawn_button(parent: &mut ChildSpawnerCommands, label: &str, kind: SetupButton, border: Color) {
    parent
        .spawn((
            Button,
            kind,
            Node {
                padding: UiRect::axes(Val::Px(16.0), Val::Px(10.0)),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(BACKGROUND),
            BorderColor::all(border),
        ))
        .with_children(|btn| {
            btn.spawn((
                Text::new(label),
                TextFont {
                    font_size: FontSize::Px(16.0),
                    ..default()
                },
                TextColor(TEXT),
            ));
        });
}

fn handle_buttons(
    mut interactions: Query<(&Interaction, &SetupButton), Changed<Interaction>>,
    mut state: ResMut<SetupState>,
    mut exit: MessageWriter<AppExit>,
) {
    for (interaction, button) in &mut interactions {
        if *interaction != Interaction::Pressed {
            continue;
        }
        crate::ui_sound::request("play_gui_interface_buttonclick");
        trigger_action(*button, &mut state, &mut exit);
    }
}

fn handle_keys(
    keys: Res<ButtonInput<KeyCode>>,
    mut state: ResMut<SetupState>,
    mut exit: MessageWriter<AppExit>,
) {
    if keys.just_pressed(KeyCode::Escape) {
        trigger_action(SetupButton::Quit, &mut state, &mut exit);
    } else if keys.just_pressed(KeyCode::Enter) {
        trigger_action(SetupButton::Continue, &mut state, &mut exit);
    } else if keys.just_pressed(KeyCode::Space) {
        trigger_action(SetupButton::Choose, &mut state, &mut exit);
    }
}

fn trigger_action(action: SetupButton, state: &mut SetupState, exit: &mut MessageWriter<AppExit>) {
    match action {
        SetupButton::Choose => {
            if let Some(folder) = rfd::FileDialog::new()
                .set_title("Choose Star Wars: The Old Republic folder")
                .pick_folder()
            {
                state.status = match validate_install(&folder) {
                    Ok(valid) => Status::Valid(valid),
                    Err(reason) => Status::Invalid(folder, reason),
                };
                state.dirty = true;
            }
        }
        SetupButton::Continue => {
            if let Status::Valid(path) = &state.status {
                if let Err(error) = save_game_dir(path) {
                    state.status =
                        Status::Invalid(path.clone(), format!("Could not save: {error}"));
                    state.dirty = true;
                } else {
                    FINISHED.store(true, Ordering::Release);
                    exit.write(AppExit::Success);
                }
            }
        }
        SetupButton::Quit => {
            exit.write(AppExit::Success);
        }
    }
}

fn sync_status(
    mut state: ResMut<SetupState>,
    mut path_q: Query<&mut Text, (With<PathText>, Without<StatusText>)>,
    mut status_q: Query<(&mut Text, &mut TextColor), With<StatusText>>,
) {
    if !state.dirty {
        return;
    }
    state.dirty = false;
    let (path_line, status_line, color) = match &state.status {
        Status::Missing => (
            "Folder: not selected".to_string(),
            "Press Space or click Choose Folder to pick your SWTOR directory.".to_string(),
            MISSING,
        ),
        Status::Valid(path) => (
            format!("Folder: {}", path.display()),
            "Valid SWTOR installation found. Press Enter or click Save and Continue.".to_string(),
            FOUND,
        ),
        Status::Invalid(path, reason) => (
            format!("Folder: {}", path.display()),
            reason.clone(),
            REFUSED,
        ),
    };
    for mut text in &mut path_q {
        **text = path_line.clone();
    }
    for (mut text, mut text_color) in &mut status_q {
        **text = status_line.clone();
        text_color.0 = color;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_install_accepts_root_or_assets_folder() {
        let root = std::env::temp_dir().join(format!("openhero-setup-test-{}", std::process::id()));
        let assets = root.join("Assets");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&assets).unwrap();
        assert!(validate_install(&root).is_err());

        std::fs::write(assets.join("swtor_main_global_1.tor"), b"MYP\0").unwrap();
        assert_eq!(validate_install(&root).unwrap(), root);
        assert_eq!(validate_install(&assets).unwrap(), root);
        let _ = std::fs::remove_dir_all(&root);
    }
}
