//! The window's name and icon. Run against a SWTOR install, OpenHero calls
//! itself "OpenHero Old Republic" and wears the game's own icon, read from
//! the install's client at startup (never copied anywhere); otherwise it
//! stays "OpenHero viewer" with the default icon.

use std::path::Path;

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

/// The window title with no SWTOR install behind it.
pub const PLAIN_TITLE: &str = "OpenHero viewer";
/// The window title when OpenHero runs against a SWTOR install.
pub const SWTOR_TITLE: &str = "OpenHero Old Republic";

/// Whether `dir` is a SWTOR install: the game's client in
/// `swtor/retailclient`, or its `swtor_*.tor` archives in `Assets`.
pub fn is_swtor_install(dir: &Path) -> bool {
    if dir
        .join("swtor")
        .join("retailclient")
        .join("swtor.exe")
        .is_file()
    {
        return true;
    }
    std::fs::read_dir(dir.join("Assets")).is_ok_and(|entries| {
        entries.flatten().any(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            name.starts_with("swtor_") && name.ends_with(".tor")
        })
    })
}

/// The title for the install OpenHero runs against.
pub fn title() -> &'static str {
    match tor_vfs::Install::find() {
        Some(dir) if is_swtor_install(&dir) => SWTOR_TITLE,
        _ => PLAIN_TITLE,
    }
}

/// An icon picture: RGBA rows, top first.
#[derive(Debug, Clone, PartialEq)]
pub struct IconImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Sets the SWTOR icon on the main window once it exists.
pub struct WindowBrandPlugin;

impl Plugin for WindowBrandPlugin {
    fn build(&self, app: &mut App) {
        let icons = tor_vfs::Install::find()
            .filter(|dir| is_swtor_install(dir))
            .and_then(|dir| {
                let found = swtor_icons(&dir);
                if found.is_none() {
                    warn!("window icon: no icon read from the SWTOR install; keeping the default");
                }
                found
            });
        if let Some(icons) = icons {
            app.insert_resource(PendingIcon(Some(icons)))
                .add_systems(Update, set_icon);
        }
    }
}

/// The small (title bar) and large (taskbar) icons still to set.
#[derive(Resource)]
struct PendingIcon(Option<(IconImage, IconImage)>);

fn set_icon(
    mut pending: ResMut<PendingIcon>,
    window: Query<Entity, With<PrimaryWindow>>,
    _main_thread: bevy::ecs::system::NonSendMarker,
) {
    #[cfg_attr(not(windows), allow(unused_variables))]
    let Some((small, large)) = pending.0.as_ref() else {
        return;
    };
    let Ok(entity) = window.single() else {
        return;
    };
    let done = bevy::winit::WINIT_WINDOWS.with_borrow(|windows| {
        let Some(win) = windows.get_window(entity) else {
            return false;
        };
        let to_icon =
            |i: &IconImage| winit::window::Icon::from_rgba(i.rgba.clone(), i.width, i.height);
        match to_icon(small) {
            Ok(icon) => win.set_window_icon(Some(icon)),
            Err(e) => warn!("window icon: {e}"),
        }
        #[cfg(target_os = "windows")]
        {
            use winit::platform::windows::WindowExtWindows;
            match to_icon(large) {
                Ok(icon) => win.set_taskbar_icon(Some(icon)),
                Err(e) => warn!("taskbar icon: {e}"),
            }
        }
        true
    });
    if done {
        pending.0 = None;
    }
}

/// The game's icon at a title-bar size and at its largest, from the install's
/// client (which also carries a 256-pixel picture), or its launcher.
pub fn swtor_icons(dir: &Path) -> Option<(IconImage, IconImage)> {
    [
        dir.join("swtor").join("retailclient").join("swtor.exe"),
        dir.join("launcher.exe"),
    ]
    .iter()
    .find_map(|exe| {
        let bytes = std::fs::read(exe).ok()?;
        let small = exe_icon(&bytes, 32)?;
        let large = exe_icon(&bytes, 256).unwrap_or_else(|| small.clone());
        Some((small, large))
    })
}

/// The icon in a Windows program's resources whose size is closest to
/// `want` pixels (preferring one at least that big), decoded to RGBA.
pub fn exe_icon(exe: &[u8], want: u32) -> Option<IconImage> {
    let res = Resources::read(exe)?;
    let group = res.first_of_type(RT_GROUP_ICON)?;
    // GRPICONDIR: reserved, type, count, then 14-byte entries.
    // Older programs keep 1-, 4- and 8-bit pictures beside the full-colour
    // ones; only the 32-bit ones (bitmap or PNG) are read.
    let count = u16_at(group, 4)? as usize;
    let rank = |s: u32| if s >= want { s - want } else { 1000 + want - s };
    let mut sizes: Vec<(u32, u16)> = (0..count)
        .filter_map(|i| {
            let e = group.get(6 + i * 14..6 + i * 14 + 14)?;
            let size = if e[0] == 0 { 256 } else { e[0] as u32 };
            let bits = u16::from_le_bytes([e[6], e[7]]);
            (bits == 32).then(|| (size, u16::from_le_bytes([e[12], e[13]])))
        })
        .collect();
    sizes.sort_by_key(|(size, _)| rank(*size));
    sizes
        .into_iter()
        .find_map(|(_, id)| decode_icon(res.by_id(RT_ICON, id as u32)?))
}

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// A program's resource tree: the file, the resource section's start in the
/// file and its virtual address.
struct Resources<'a> {
    file: &'a [u8],
    base: usize,
    sections: Vec<(u32, u32, u32)>,
}

impl<'a> Resources<'a> {
    fn read(file: &'a [u8]) -> Option<Self> {
        if file.get(0..2)? != b"MZ" {
            return None;
        }
        let pe = u32_at(file, 0x3c)? as usize;
        if file.get(pe..pe + 4)? != b"PE\0\0" {
            return None;
        }
        let coff = pe + 4;
        let n_sections = u16_at(file, coff + 2)? as usize;
        let opt_size = u16_at(file, coff + 16)? as usize;
        let opt = coff + 20;
        let dirs = match u16_at(file, opt)? {
            0x10b => opt + 96,
            0x20b => opt + 112,
            _ => return None,
        };
        let res_rva = u32_at(file, dirs + 2 * 8)?;
        let table = opt + opt_size;
        let mut sections = Vec::with_capacity(n_sections);
        for i in 0..n_sections {
            let s = table + i * 40;
            let vsize = u32_at(file, s + 8)?;
            let va = u32_at(file, s + 12)?;
            let raw = u32_at(file, s + 20)?;
            sections.push((va, vsize.max(u32_at(file, s + 16)?), raw));
        }
        let mut res = Resources {
            file,
            base: 0,
            sections,
        };
        res.base = res.offset(res_rva)?;
        Some(res)
    }

    /// A virtual address's place in the file.
    fn offset(&self, rva: u32) -> Option<usize> {
        self.sections
            .iter()
            .find(|(va, size, _)| rva >= *va && rva < va + size)
            .map(|(va, _, raw)| (rva - va + raw) as usize)
    }

    /// The entries of the directory at `at` (relative to the section):
    /// each id (names count as none) and where it points.
    fn entries(&self, at: usize) -> Option<Vec<(Option<u32>, u32)>> {
        let dir = self.base + at;
        let named = u16_at(self.file, dir + 12)? as usize;
        let ids = u16_at(self.file, dir + 14)? as usize;
        (0..named + ids)
            .map(|i| {
                let e = dir + 16 + i * 8;
                let name = u32_at(self.file, e)?;
                let to = u32_at(self.file, e + 4)?;
                Some(((name & 0x8000_0000 == 0).then_some(name), to))
            })
            .collect()
    }

    /// Follows a directory link down to the first piece of data under it.
    fn first_data(&self, mut to: u32) -> Option<&'a [u8]> {
        while to & 0x8000_0000 != 0 {
            to = self.entries((to & 0x7fff_ffff) as usize)?.first()?.1;
        }
        let entry = self.base + to as usize;
        let rva = u32_at(self.file, entry)?;
        let size = u32_at(self.file, entry + 4)? as usize;
        let at = self.offset(rva)?;
        self.file.get(at..at + size)
    }

    fn type_dir(&self, kind: u32) -> Option<u32> {
        self.entries(0)?
            .into_iter()
            .find(|(id, _)| *id == Some(kind))
            .map(|(_, to)| to)
    }

    fn first_of_type(&self, kind: u32) -> Option<&'a [u8]> {
        self.first_data(self.type_dir(kind)?)
    }

    fn by_id(&self, kind: u32, id: u32) -> Option<&'a [u8]> {
        let names = self.type_dir(kind)?;
        let (_, to) = self
            .entries((names & 0x7fff_ffff) as usize)?
            .into_iter()
            .find(|(n, _)| *n == Some(id))?;
        self.first_data(to)
    }
}

/// One icon image: a PNG, or a 32-bit bitmap stored bottom row first with
/// doubled height (the second half is the transparency mask).
fn decode_icon(data: &[u8]) -> Option<IconImage> {
    if data.starts_with(b"\x89PNG") {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().ok()?;
        let mut buf = vec![0; reader.output_buffer_size()?];
        let info = reader.next_frame(&mut buf).ok()?;
        let px = (info.width * info.height) as usize;
        let rgba = match info.color_type {
            png::ColorType::Rgba => buf[..px * 4].to_vec(),
            png::ColorType::Rgb => buf[..px * 3]
                .chunks(3)
                .flat_map(|c| [c[0], c[1], c[2], 255])
                .collect(),
            _ => return None,
        };
        return Some(IconImage {
            width: info.width,
            height: info.height,
            rgba,
        });
    }
    let header = u32_at(data, 0)? as usize;
    let width = u32_at(data, 4)?;
    let height = u32_at(data, 8)? / 2;
    if u16_at(data, 14)? != 32 || width == 0 || height == 0 {
        return None;
    }
    let row = width as usize * 4;
    let pixels = data.get(header..header + row * height as usize)?;
    let mut rgba = Vec::with_capacity(pixels.len());
    for y in (0..height as usize).rev() {
        for p in pixels[y * row..(y + 1) * row].chunks(4) {
            rgba.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
    }
    Some(IconImage {
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("openhero_brand_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_folder_without_the_game_is_not_swtor() {
        let dir = temp_dir("plain");
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        std::fs::write(dir.join("Assets/other_1.tor"), b"").unwrap();
        assert!(!is_swtor_install(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_game_archives_or_client_mark_a_swtor_install() {
        let dir = temp_dir("archives");
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        std::fs::write(dir.join("Assets/swtor_main_global_1.tor"), b"").unwrap();
        assert!(is_swtor_install(&dir));
        let _ = std::fs::remove_dir_all(&dir);

        let dir = temp_dir("client");
        std::fs::create_dir_all(dir.join("swtor/retailclient")).unwrap();
        std::fs::write(dir.join("swtor/retailclient/swtor.exe"), b"").unwrap();
        assert!(is_swtor_install(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_32_bit_bitmap_icon_is_flipped_and_swizzled() {
        // 1x1 icon: BITMAPINFOHEADER (40 bytes), height doubled, one BGRA
        // pixel, then a 4-byte AND mask row.
        let mut data = vec![0u8; 40];
        data[0..4].copy_from_slice(&40u32.to_le_bytes());
        data[4..8].copy_from_slice(&1u32.to_le_bytes());
        data[8..12].copy_from_slice(&2u32.to_le_bytes());
        data[12..14].copy_from_slice(&1u16.to_le_bytes());
        data[14..16].copy_from_slice(&32u16.to_le_bytes());
        data.extend_from_slice(&[10, 20, 30, 255]);
        data.extend_from_slice(&[0; 4]);
        let icon = decode_icon(&data).unwrap();
        assert_eq!((icon.width, icon.height), (1, 1));
        assert_eq!(icon.rgba, vec![30, 20, 10, 255]);
    }

    #[test]
    fn not_a_program_gives_no_icon() {
        assert_eq!(exe_icon(b"not an exe at all", 32), None);
    }

    /// Reads the icon from the install the viewer would use, when one is
    /// there (`cargo test -- --ignored`).
    #[test]
    #[ignore]
    fn reads_the_installed_client_icon() {
        let dir = tor_vfs::Install::find().expect("install");
        let (small, large) = swtor_icons(&dir).expect("icons");
        assert!(small.width >= 16 && large.width >= small.width);
        assert_eq!(small.rgba.len(), (small.width * small.height * 4) as usize);
        eprintln!(
            "small {}x{}, large {}x{}",
            small.width, small.height, large.width, large.height
        );
    }
}
