//! The gamepads behind Steam.
//!
//! Steam hides the player's gamepad from the game and shows one of its own,
//! which calls itself an Xbox 360 gamepad. It describes the real gamepads in a
//! small text file, whose path the game gets in the variable
//! `SteamVirtualGamepadInfo`. SDL reads the same file. Valve does not document
//! it, so everything here also works without it.
//!
//! ```text
//! [slot 0]
//! name=Steam Deck Controller
//! VID=0x28de
//! PID=0x1205
//! type=unknown
//! ```
//!
//! A slot is one of Steam's gamepads. Its number is also in that gamepad's
//! name, "Microsoft X-Box 360 pad 0", but Bevy does not pass this name on.
//! While Steam has several gamepads, the game therefore reads their buttons
//! from Linux itself to learn which one was used.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use bevy::input::gamepad::Gamepad;
use bevy::prelude::*;

/// Valve's number among the makers of USB devices.
pub(super) const VALVE: u16 = 0x28de;
/// The number of Steam's own gamepad among Valve's devices.
const STEAMS_OWN: u16 = 0x11ff;
/// How often the game looks whether Steam changed the file.
const PAUSE: Duration = Duration::from_secs(3);

/// Whether this is one of the gamepads that Steam puts in place of the
/// player's.
pub(super) fn is_steams_own(pad: &Gamepad) -> bool {
    (pad.vendor_id(), pad.product_id()) == (Some(VALVE), Some(STEAMS_OWN))
}

/// A real gamepad, as Steam describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct RealPad {
    pub name: String,
    pub vendor: Option<u16>,
    pub product: Option<u16>,
    /// Steam's word for it, such as `ps5`, `xboxone`, `switchpro` or
    /// `unknown`.
    pub kind: String,
}

impl std::fmt::Display for RealPad {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [vendor, product] = [self.vendor, self.product].map(Option::unwrap_or_default);
        let (name, kind) = (&self.name, &self.kind);
        write!(f, "\"{name}\" ({vendor:04x}:{product:04x}, {kind})")
    }
}

/// The gamepads that Steam passes on.
#[derive(Resource, Default)]
pub(super) struct SteamPads {
    file: Option<PathBuf>,
    looked: Option<Instant>,
    /// When Steam wrote the file, and its length.
    version: Option<(SystemTime, u64)>,
    slots: BTreeMap<u32, RealPad>,
    /// The slot that was used last.
    used: Option<u32>,
    #[cfg(target_os = "linux")]
    buttons: linux::Buttons,
}

impl SteamPads {
    /// The file that Steam told this program about.
    pub(super) fn from_steam() -> Self {
        Self::from_file(std::env::var_os("SteamVirtualGamepadInfo").map(PathBuf::from))
    }

    pub(super) fn from_file(file: Option<PathBuf>) -> Self {
        Self { file, ..default() }
    }

    /// Reads the file again if Steam changed it. Returns whether the gamepads
    /// are others now. The game looks every three seconds, and also `at_once`
    /// when a gamepad came or went.
    pub(super) fn look(&mut self, now: Instant, at_once: bool) -> bool {
        let Some(file) = &self.file else {
            return false;
        };
        let due = self.looked.is_none_or(|t| now.duration_since(t) >= PAUSE);
        if !due && !at_once {
            return false;
        }
        self.looked = Some(now);
        let about = std::fs::metadata(file).ok();
        let version = about.and_then(|m| Some((m.modified().ok()?, m.len())));
        if version == self.version && !at_once {
            return false;
        }
        self.version = version;
        let text = std::fs::read(file).unwrap_or_default();
        let slots = parse(&String::from_utf8_lossy(&text));
        #[cfg(target_os = "linux")]
        {
            self.buttons = if slots.len() > 1 {
                linux::Buttons::open()
            } else {
                default()
            };
        }
        let others = slots != self.slots;
        self.slots = slots;
        others
    }

    /// One of Steam's gamepads was used. This finds out which one.
    pub(super) fn note_use(&mut self) {
        #[cfg(target_os = "linux")]
        if let Some(slot) = self.buttons.used_last() {
            self.used = Some(slot);
        }
    }

    /// The real gamepad behind the one of Steam's that was used last. While
    /// the game does not know which one that was, it is the first.
    pub(super) fn in_use(&self) -> Option<&RealPad> {
        let used = self.used.and_then(|slot| self.slots.get(&slot));
        used.or_else(|| self.slots.values().next())
    }

    /// Whether Steam passes on what this gamepad does. The gamepad itself can
    /// still report to the game as well.
    pub(super) fn passes_on(&self, pad: &Gamepad) -> bool {
        let real = (pad.vendor_id(), pad.product_id());
        real.0.is_some() && self.slots.values().any(|s| (s.vendor, s.product) == real)
    }
}

/// The gamepads in Steam's file, by their slots.
fn parse(text: &str) -> BTreeMap<u32, RealPad> {
    let mut slots = BTreeMap::new();
    let mut slot = None;
    for line in text.lines().map(str::trim) {
        if let Some(number) = line.strip_prefix("[slot ") {
            slot = number.trim_end_matches(']').trim().parse().ok();
        } else if let (Some(slot), Some((key, value))) = (slot, line.split_once('=')) {
            let pad: &mut RealPad = slots.entry(slot).or_default();
            match key {
                "name" => pad.name = value.into(),
                "VID" => pad.vendor = usb_number(value),
                "PID" => pad.product = usb_number(value),
                "type" => pad.kind = value.into(),
                _ => {}
            }
        }
    }
    slots
}

/// A number such as `0x28de`.
fn usb_number(text: &str) -> Option<u16> {
    u16::from_str_radix(text.strip_prefix("0x")?, 16).ok()
}

/// Which of Steam's gamepads was used, from Linux's own files.
#[cfg(target_os = "linux")]
mod linux {
    use std::fs::{File, OpenOptions};
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;

    /// The size of `input_event`, one report of a device: the seconds and
    /// microseconds of its time, its type, its code and its value.
    const REPORT: usize = 24;

    /// Steam's gamepads by their slots, open for reading.
    #[derive(Default)]
    pub(super) struct Buttons(Vec<(u32, File)>);

    impl Buttons {
        pub(super) fn open() -> Self {
            let devices = std::fs::read("/proc/bus/input/devices").unwrap_or_default();
            let mut open = Vec::new();
            for (slot, file) in steams_own(&String::from_utf8_lossy(&devices)) {
                let mut how = OpenOptions::new();
                // Without a new report the game must not wait for one.
                how.read(true).custom_flags(libc::O_NONBLOCK);
                if let Ok(file) = how.open(format!("/dev/input/{file}")) {
                    open.push((slot, file));
                }
            }
            Self(open)
        }

        /// The slot of the newest press since the last call.
        pub(super) fn used_last(&mut self) -> Option<u32> {
            let presses = self.0.iter_mut();
            let presses = presses.filter_map(|(slot, file)| Some((last_press(file)?, *slot)));
            presses.max().map(|(_, slot)| slot)
        }
    }

    /// Steam's gamepads in Linux's list of input devices: each one's slot and
    /// the name of its file.
    fn steams_own(devices: &str) -> Vec<(u32, &str)> {
        devices.split("\n\n").filter_map(slot_and_file).collect()
    }

    fn slot_and_file(device: &str) -> Option<(u32, &str)> {
        let line = |start| device.lines().find_map(|l| l.strip_prefix(start));
        if !line("I: ")?.contains("Vendor=28de Product=11ff") {
            return None;
        }
        let name = line("N: Name=")?.trim_matches('"');
        let slot = name.rsplit_once("pad ")?.1.parse().ok()?;
        let mut files = line("H: Handlers=")?.split_whitespace();
        Some((slot, files.find(|f| f.starts_with("event"))?))
    }

    /// Takes the reports since the last call, and returns the time of the last
    /// press among them.
    fn last_press(device: &mut impl Read) -> Option<(i64, i64)> {
        let mut last = None;
        let mut reports = [0; REPORT * 64];
        while let Ok(length) = device.read(&mut reports)
            && length > 0
        {
            for report in reports[..length].chunks_exact(REPORT) {
                let time = |at: usize| i64::from_ne_bytes(report[at..at + 8].try_into().unwrap());
                let half = |at: usize| u16::from_ne_bytes([report[at], report[at + 1]]);
                let value = i32::from_ne_bytes(report[20..].try_into().unwrap());
                if is_press(half(16), half(18), value) {
                    last = Some((time(0), time(8)));
                }
            }
        }
        last
    }

    /// Whether a report means that a button is down. The triggers and the
    /// D-pad of Steam's gamepad report as axes, which rest at 0.
    fn is_press(kind: u16, code: u16, value: i32) -> bool {
        const KEY: u16 = 1;
        const AXIS: u16 = 3;
        /// `ABS_Z`, `ABS_RZ`, `ABS_HAT0X` and `ABS_HAT0Y`.
        const TRIGGERS_AND_D_PAD: [u16; 4] = [2, 5, 16, 17];
        match kind {
            KEY => value == 1,
            AXIS => TRIGGERS_AND_D_PAD.contains(&code) && value != 0,
            _ => false,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn steams_gamepads_are_found_among_the_devices() {
            let devices = r#"I: Bus=0011 Vendor=0001 Product=0001 Version=ab41
N: Name="AT Translated Set 2 keyboard"
H: Handlers=sysrq kbd event3 leds

I: Bus=0003 Vendor=28de Product=11ff Version=0001
N: Name="Microsoft X-Box 360 pad 0"
P: Phys=
S: Sysfs=/devices/virtual/input/input12
H: Handlers=event10 js0

I: Bus=0005 Vendor=054c Product=0ce6 Version=8100
N: Name="DualSense Wireless Controller"
H: Handlers=event12 js1

I: Bus=0003 Vendor=28de Product=11ff Version=0001
N: Name="Microsoft X-Box 360 pad 1"
H: Handlers=js2 event14
"#;
            assert_eq!(steams_own(devices), [(0, "event10"), (1, "event14")]);
            assert!(steams_own("").is_empty());
        }

        fn report(second: i64, kind: u16, code: u16, value: i32) -> Vec<u8> {
            let mut out = Vec::new();
            out.extend(second.to_ne_bytes());
            out.extend(5i64.to_ne_bytes());
            out.extend(kind.to_ne_bytes());
            out.extend(code.to_ne_bytes());
            out.extend(value.to_ne_bytes());
            assert_eq!(out.len(), REPORT);
            out
        }

        #[test]
        fn the_last_press_is_read_from_the_reports() {
            let (key, axis) = (1, 3);
            let (a_button, left_stick, d_pad) = (0x130, 0, 17);
            let reports = [
                report(10, key, a_button, 1),
                report(11, key, a_button, 0),
                report(12, axis, d_pad, -1),
                report(13, axis, d_pad, 0),
                report(14, axis, left_stick, 900),
                report(14, 0, 0, 0),
            ];
            let read = |reports: &[Vec<u8>]| last_press(&mut reports.concat().as_slice());
            assert_eq!(read(&reports), Some((12, 5)));
            assert_eq!(read(&reports[..2]), Some((10, 5)));
            // The stick alone does not say that the gamepad is in use.
            assert_eq!(read(&reports[4..]), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a Steam Deck's file says, from <https://github.com/libsdl-org/SDL/issues/14410>.
    const DECK: &str = "[slot 0]
name=Steam Deck Controller
VID=0x28de
PID=0x1205
handle=0x0000000000000001
type=unknown
";

    fn pad(name: &str, vendor: u16, product: u16, kind: &str) -> RealPad {
        RealPad {
            name: name.into(),
            vendor: Some(vendor),
            product: Some(product),
            kind: kind.into(),
        }
    }

    #[test]
    fn steams_file_names_the_real_gamepads() {
        let deck = pad("Steam Deck Controller", VALVE, 0x1205, "unknown");
        assert_eq!(parse(DECK), BTreeMap::from([(0, deck.clone())]));
        let two = format!(
            "{DECK}\r\n[slot 3]\r\nname=PS4 Controller\r\nVID=0x054c\r\nPID=0x09cc\r\ntype=ps4"
        );
        let ps4 = pad("PS4 Controller", 0x054c, 0x09cc, "ps4");
        assert_eq!(parse(&two), BTreeMap::from([(0, deck), (3, ps4)]));
    }

    #[test]
    fn a_file_that_looks_different_does_no_harm() {
        for text in [
            "",
            "name=Lost\nVID=0x1",
            "[slot x]\nname=Lost",
            "[slot",
            "\0\0=",
        ] {
            assert!(parse(text).is_empty(), "{text:?}");
        }
        let odd = parse("[slot 1]\nVID=many\nPID=\ncolour=red\nname");
        assert_eq!(odd, BTreeMap::from([(1, RealPad::default())]));
    }

    #[test]
    fn the_file_is_read_again_when_steam_changes_it() {
        let folder = std::env::temp_dir().join(format!("openhero-steam-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("virtualgamepadinfo.txt");
        std::fs::write(&file, DECK).unwrap();

        let start = Instant::now();
        let after = |seconds: u64| start + Duration::from_secs(seconds);
        let mut pads = SteamPads::from_file(Some(file.clone()));
        let name = |pads: &SteamPads| pads.in_use().map(|p| p.name.clone());
        assert_eq!(name(&pads), None);
        assert!(pads.look(start, false));
        assert_eq!(name(&pads).as_deref(), Some("Steam Deck Controller"));
        assert!(!pads.look(after(4), false), "nothing changed");

        std::fs::write(&file, DECK.replace("Steam Deck Controller", "PS5")).unwrap();
        assert!(!pads.look(after(5), false), "it looked a second ago");
        assert!(pads.look(after(7), false));
        assert_eq!(name(&pads).as_deref(), Some("PS5"));

        // A gamepad that comes or goes is a reason to look at once.
        std::fs::remove_file(&file).unwrap();
        assert!(pads.look(after(7), true));
        assert_eq!(name(&pads), None);
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(!SteamPads::from_file(None).look(start, true));
    }
}
