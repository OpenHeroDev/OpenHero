//! Runs copies of the real HUD side by side with the same input and compares
//! their pictures. It needs the installed game and a GPU, so it only runs on
//! request:
//!
//! `OPENHERO_HUD_QUALITY=high scripts/test-quick.sh -p flash_hud --lib live_hud_looks_alike -- --ignored --nocapture`
//!
//! Each test prints how many frames differed in each step. A difference of a
//! frame or two is a matter of timing, and so is the clock on the minimap. Any
//! other one that is left at the end of a step is worth a look.
//!
//! `OPENHERO_HUD_COMPARE_DIR` names a folder for the pictures that differ at
//! the end of a step.

use std::time::Duration;

use crate::{FlashHud, Mouse, Stage, Value, hud_renderer, lock_player_slot};

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const STEP: Duration = Duration::from_millis(33);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// The HUD as the game runs it.
    Normal,
    /// The same again. What differs here is chance, such as a clock.
    Again,
    /// Every frame draws the whole picture.
    Full,
    /// Hidden clips keep running.
    HiddenRun,
}

struct OneHud {
    kind: Kind,
    hud: FlashHud,
    picture: Vec<u8>,
}

impl OneHud {
    fn new(kind: Kind) -> Self {
        let root = tor_vfs::Install::find().expect("no SWTOR install found");
        let install = tor_vfs::Install::open(&root).expect("the install opens");
        let hud = FlashHud::new(install, WIDTH, HEIGHT).expect("the HUD starts");
        let mut copy = Self {
            kind,
            hud,
            picture: Vec::new(),
        };
        if kind == Kind::Full {
            let mut player =
                lock_player_slot(&copy.hud.player, &mut copy.hud.poison_error).unwrap();
            hud_renderer(&mut player).unwrap().set_full_redraw(true);
        }
        for _ in 0..400 {
            copy.tick();
            if copy.hud.stage() == Stage::Ready {
                break;
            }
        }
        assert!(copy.hud.stage() == Stage::Ready, "the HUD is not ready");
        copy
    }

    fn tick(&mut self) {
        if self.kind == Kind::HiddenRun {
            self.hud
                .set_now("_global", "noInvisibleAdvance", Value::Bool(false));
        }
        self.hud.tick(STEP);
    }

    /// One frame. Answers whether the picture was drawn.
    fn frame(&mut self) -> bool {
        self.tick();
        if self.kind == Kind::Full {
            self.hud.request_render();
        }
        self.hud.render_into(&mut self.picture, true).is_some()
    }
}

/// How many pixels differ by more than a shade, and the box around them.
fn difference(a: &[u8], b: &[u8]) -> (usize, [usize; 4]) {
    let (mut count, mut area) = (0, [usize::MAX, usize::MAX, 0, 0]);
    for (at, (a, b)) in a.chunks_exact(4).zip(b.chunks_exact(4)).enumerate() {
        if a != b && a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > 12) {
            let (x, y) = (at % WIDTH as usize, at / WIDTH as usize);
            count += 1;
            area = [
                area[0].min(x),
                area[1].min(y),
                area[2].max(x),
                area[3].max(y),
            ];
        }
    }
    (count, area)
}

fn save(name: &str, picture: &[u8]) {
    let Some(folder) = std::env::var_os("OPENHERO_HUD_COMPARE_DIR") else {
        return;
    };
    let mut out = format!("P6 {WIDTH} {HEIGHT} 255\n").into_bytes();
    out.extend(picture.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
    std::fs::write(std::path::Path::new(&folder).join(name), out).unwrap();
}

struct Pair {
    copies: Vec<OneHud>,
    /// The frames that differed, the longest run of them, the present run and
    /// the most pixels.
    seen: [usize; 4],
    frames: usize,
    drawn: usize,
}

impl Pair {
    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            let drawn: Vec<bool> = self.copies.iter_mut().map(OneHud::frame).collect();
            self.frames += 1;
            self.drawn += usize::from(drawn[0]);
            let (pixels, _) = difference(&self.copies[0].picture, &self.copies[1].picture);
            let seen = &mut self.seen;
            if pixels > 0 {
                seen[0] += 1;
                seen[2] += 1;
                seen[1] = seen[1].max(seen[2]);
                seen[3] = seen[3].max(pixels);
            } else {
                seen[2] = 0;
            }
        }
    }

    fn each(&mut self, act: impl Fn(&mut FlashHud)) {
        for copy in &mut self.copies {
            act(&mut copy.hud);
        }
    }

    fn sweep(&mut self, columns: u32, rows: u32, frames: usize) {
        for row in 0..rows {
            for column in 0..columns {
                let x = f64::from(WIDTH) * (f64::from(column) + 0.5) / f64::from(columns);
                let y = f64::from(HEIGHT) * (f64::from(row) + 0.5) / f64::from(rows);
                self.each(|hud| hud.mouse(Mouse::Move { x, y }));
                self.frames(frames);
            }
        }
    }

    fn report(&mut self, what: &str) {
        let mut line = format!("{what}: {} of {} frames drew.", self.drawn, self.frames);
        let [frames, longest, _, most] = self.seen;
        line += &format!(" {frames} differ, at most {longest} in a row and {most} pixels.");
        let (left, area) = difference(&self.copies[0].picture, &self.copies[1].picture);
        if left > 0 {
            line += &format!(" At the end {left} pixels in {area:?} differ.");
            let file = format!("{:?}_{}", self.copies[1].kind, what.replace(' ', "_"));
            save(&format!("{file}_normal.ppm"), &self.copies[0].picture);
            save(&format!("{file}_other.ppm"), &self.copies[1].picture);
        }
        println!("{line}");
        self.seen = [0; 4];
        (self.frames, self.drawn) = (0, 0);
    }
}

#[test]
#[ignore = "needs the installed game and takes about a minute"]
fn live_hud_looks_alike_when_run_again() {
    compare(Kind::Again);
}

#[test]
#[ignore = "needs the installed game and takes about a minute"]
fn live_hud_looks_alike_with_full_redraws() {
    compare(Kind::Full);
}

#[test]
#[ignore = "needs the installed game and takes about a minute"]
fn live_hud_looks_alike_when_hidden_clips_run() {
    compare(Kind::HiddenRun);
}

fn compare(kind: Kind) {
    let mut all = Pair {
        copies: [Kind::Normal, kind].map(OneHud::new).into(),
        seen: [0; 4],
        frames: 0,
        drawn: 0,
    };
    let player = Value::Number(1001.0);
    all.each(|hud| {
        hud.invoke("setPlayerId", vec![player.clone()]);
        for (name, value) in [
            ("setCharacterName", Value::String("Hero".into())),
            ("setCharacterLevel", Value::Number(2.0)),
            ("setCharacterMaxHealth", Value::Number(520.0)),
            ("setCharacterHealth", Value::Number(520.0)),
            ("setCharacterClass", Value::String("Jedi Guardian".into())),
        ] {
            hud.invoke(name, vec![player.clone(), value]);
        }
    });
    all.frames(40);
    all.report("at rest");
    all.sweep(16, 9, 2);
    all.report("mouse over the HUD");
    for round in ["first", "second"] {
        let windows = [
            "onChangedMissionLogEnabled",
            "onChangedWorldMapEnabled",
            "onChangedShipSheetEnabled",
            "onChangedGuiCrewSkillsEnabled",
            "onChangedPreferencesEnabled",
            "onChangedLegacyWindowEnabled",
            "onChangedCodexEnabled",
            "setShowMailWindow",
        ];
        // `OPENHERO_HUD_COMPARE_HALF` picks the first or the last four, so that
        // two runs can share the work.
        let half = match std::env::var("OPENHERO_HUD_COMPARE_HALF").as_deref() {
            Ok("1") => &windows[..4],
            Ok("2") => &windows[4..],
            _ => &windows[..],
        };
        for &event in half {
            all.each(|hud| hud.invoke(event, vec![Value::Bool(true)]));
            all.frames(18);
            all.report(&format!("{round} {event} open"));
            all.sweep(4, 3, 2);
            all.report(&format!("{round} {event} mouse"));
            all.each(|hud| hud.invoke(event, vec![Value::Bool(false)]));
            all.frames(8);
            all.report(&format!("{round} {event} closed"));
        }
    }
}
