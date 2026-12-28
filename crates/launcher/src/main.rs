//! `openhero-launcher`: opens OpenHero's launcher window.
//!
//! The window itself is part of the `openhero` program, which draws it when it
//! is given `--launcher` (`crates/openhero/src/launcher`). This program only
//! starts that one from the same folder, so a player can double-click a
//! launcher without typing anything.

// A double-click on Windows opens no console window.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::Command;

const PROGRAM: &str = if cfg!(windows) {
    "openhero.exe"
} else {
    "openhero"
};

/// The OpenHero program in `folder`.
fn program(folder: &Path) -> Result<PathBuf, String> {
    let program = folder.join(PROGRAM);
    if program.is_file() {
        Ok(program)
    } else {
        Err(format!(
            "{PROGRAM} is not in {}. Keep the launcher in the folder that OpenHero was unzipped into.",
            folder.display()
        ))
    }
}

/// Opens the launcher window. Returns only an error on Linux, where the
/// OpenHero program takes this one's place.
fn open() -> Result<(), String> {
    let me = std::env::current_exe()
        .map_err(|e| format!("The launcher could not find its own folder: {e}"))?;
    let folder = me.parent().unwrap_or(Path::new("."));
    let mut command = Command::new(program(folder)?);
    command
        .arg("--launcher")
        .args(std::env::args_os().skip(1))
        // The game finds its `data` folder from here.
        .current_dir(folder);
    start(command).map_err(|e| format!("{PROGRAM} could not be started: {e}"))
}

#[cfg(unix)]
fn start(mut command: Command) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt as _;
    Err(command.exec())
}

#[cfg(windows)]
fn start(mut command: Command) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt as _;
    /// Keeps the console window of `openhero.exe` hidden.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW).spawn().map(drop)
}

#[cfg(windows)]
fn tell(problem: &str) {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(
            owner: *mut std::ffi::c_void,
            text: *const u16,
            title: *const u16,
            kind: u32,
        ) -> i32;
    }
    const ICON_ERROR: u32 = 0x10;
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
    let (text, title) = (wide(problem), wide("OpenHero"));
    // SAFETY: both strings end in a zero and outlive the call, and a null
    // owner means the box belongs to no window.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            ICON_ERROR,
        )
    };
}

#[cfg(not(windows))]
fn tell(problem: &str) {
    eprintln!("{problem}");
}

fn main() {
    if let Err(problem) = open() {
        tell(&problem);
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_must_be_in_the_same_folder() {
        let folder = std::env::temp_dir().join(format!("openhero-stub-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert!(program(&folder).unwrap_err().contains(PROGRAM));
        std::fs::write(folder.join(PROGRAM), "x").unwrap();
        assert_eq!(program(&folder).unwrap(), folder.join(PROGRAM));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
