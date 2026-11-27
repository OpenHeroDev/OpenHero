//! What the viewer needs that can be tested without a window: device names
//! into `input`'s, sim space into Bevy's, the camera's place, the demo arena.

pub mod model;
pub mod options;
pub mod talk;

use bevy::input::gamepad::GamepadButton;
use bevy::input::keyboard::KeyCode;
use bevy::math::Vec3;
use fmt_swtor::area::Area;
use play::EntityId;
use play::camera::Rig;
use play::rotation::{self, Priority, ability};
use sim::ai::Brain;
use sim::resolve::{Attack, DamageType};
use sim::{AbilityDef, Defence, Unit, World};
use swtor_prep::combat::{Activation, Pool};

/// A key as `input` names it: Bevy's own name (`KeyW`, `Digit1`, `Tab`).
pub fn key_name(k: KeyCode) -> String {
    format!("{k:?}")
}

/// Bevy's pad buttons as `input`'s. Bevy calls the bumpers `LeftTrigger`
/// and `RightTrigger` and the analog triggers `...Trigger2`; the analog
/// triggers come in as axes instead (`input::PadAxis`), so they map to none.
pub fn pad_button(b: GamepadButton) -> Option<input::PadButton> {
    use input::PadButton as P;
    Some(match b {
        GamepadButton::South => P::South,
        GamepadButton::East => P::East,
        GamepadButton::West => P::West,
        GamepadButton::North => P::North,
        GamepadButton::LeftTrigger => P::LeftBumper,
        GamepadButton::RightTrigger => P::RightBumper,
        GamepadButton::Select => P::Select,
        GamepadButton::Start => P::Start,
        GamepadButton::LeftThumb => P::LeftStick,
        GamepadButton::RightThumb => P::RightStick,
        GamepadButton::DPadUp => P::DPadUp,
        GamepadButton::DPadDown => P::DPadDown,
        GamepadButton::DPadLeft => P::DPadLeft,
        GamepadButton::DPadRight => P::DPadRight,
        _ => return None,
    })
}

/// Sim space (centimetres; x right, y forward, z up) to Bevy's (metres;
/// x right, y up, -z forward).
pub fn to_bevy(p: [i32; 3]) -> Vec3 {
    Vec3::new(p[0] as f32, p[2] as f32, -(p[1] as f32)) / 100.0
}

/// A direction in `play`'s space (z up, y forward) to Bevy's.
pub fn dir_to_bevy(d: [f32; 3]) -> Vec3 {
    Vec3::new(d[0], d[2], -d[1])
}

/// Back to `play`'s space, for the reticle's eye and look direction.
pub fn from_bevy(v: Vec3) -> [f32; 3] {
    [v.x * 100.0, -v.z * 100.0, v.y * 100.0]
}

/// Stick or keys (x right, y forward, relative to the camera) turned into
/// sim-space directions by the camera's yaw.
pub fn camera_relative(x: f32, y: f32, yaw: f32) -> (f32, f32) {
    let (s, c) = yaw.sin_cos();
    // yaw 0 looks along +y; positive yaw turns toward +x.
    (x * c + y * s, -x * s + y * c)
}

/// Height of the point the camera orbits, above the character's feet.
pub const EYE_HEIGHT: f32 = 1.6;

/// Where the camera stands and what it looks at, in Bevy space.
pub fn camera_pose(rig: &Rig, feet: Vec3) -> (Vec3, Vec3) {
    let forward = dir_to_bevy(rig.forward());
    let focus = feet + Vec3::Y * EYE_HEIGHT;
    let right = forward.cross(Vec3::Y).normalize_or_zero();
    let eye = focus - forward * rig.distance + right * rig.shoulder;
    (eye, eye + forward)
}

pub const PLAYER: EntityId = EntityId(1);

/// Whether an area can replace the practice arena: it needs a readable
/// area and an arrival path with at least one point. Missing area data
/// leaves the practice arena in place.
pub fn area_in_play(area: Option<&Area>) -> bool {
    area.is_some_and(|area| area.arrival().is_some())
}

/// What area play mode reports: the rooms read and the arrival path it
/// chose. Kept separate from the viewer so the choice is testable.
pub fn area_play_report(area: &Area) -> String {
    let rooms = area.rooms.join(", ");
    match area
        .arrival()
        .and_then(|p| p.points.first().map(|point| (p, point)))
    {
        Some((path, point)) => {
            let [x, y, z] = point.position;
            format!(
                "area {}: {} rooms [{}]; spawn {} at ({x:.1}, {y:.1}, {z:.1}) heading {:.1} deg",
                area.name,
                area.rooms.len(),
                rooms,
                path.name,
                point.rotation[1].to_degrees()
            )
        }
        None => format!(
            "area {}: {} rooms [{}]; no arrival path",
            area.name,
            area.rooms.len(),
            rooms
        ),
    }
}

/// Placeholder abilities: the slot each sits in on bar 0, and its name.
pub const DEMO_SLOTS: [&str; 6] = [
    "demo.strike",
    "demo.slam",
    "demo.bleed",
    "demo.charge",
    "demo.blast",
    "demo.kick",
];
pub const BASIC_ATTACK: &str = "demo.attack";

/// A demo rotation in the priority format players edit.
pub const DEMO_ROTATION: &str = "discipline demo
use demo.bleed  if ready, in_range, target_debuff_missing demo.bleeding
use demo.charge if ready, in_range
use demo.slam   if ready, in_range, resource_at_least 3
use demo.strike if ready, in_range
";

/// The enemies' abilities, and what each teaches.
pub const FOE_SLASH: &str = "foe.slash"; // blockable
pub const FOE_HEAVY: &str = "foe.heavy"; // wound up: block it to stagger
pub const FOE_BOLT: &str = "foe.bolt"; // blaster fire: blockable
pub const FOE_ZAP: &str = "foe.zap"; // Force: unblockable, interrupt it

/// The arena: the player, melee and ranged practice enemies that fight
/// back, placeholder abilities.
pub fn demo_world() -> (World, Priority) {
    let mut w = World::default();
    // Placeholder numbers until the faithful combat model (DESIGN.md, Queue).
    let mut me = Unit::new(PLAYER, 300_000, [0, 0, 0], false);
    me.resource = Pool::new(0, 1_000, 0, 0);
    w.units.push(me);
    let melee_foes = [(0, 900), (500, 1300), (-600, 1200), (1200, 400)];
    let ranged_foes = [(-1100, 300), (200, -1000)];
    for (i, (x, y)) in melee_foes.iter().chain(&ranged_foes).enumerate() {
        let mut u = Unit::new(EntityId(10 + i as u32), 60_000, [*x, *y, 0], true);
        u.speed = 12;
        let ranged = i >= melee_foes.len();
        u.brain = Some(if ranged {
            Brain::new(
                [*x, *y, 0],
                vec![ability(FOE_ZAP), ability(FOE_BOLT)],
                1_500,
            )
        } else {
            Brain::new(
                [*x, *y, 0],
                vec![ability(FOE_HEAVY), ability(FOE_SLASH)],
                300,
            )
        });
        w.units.push(u);
    }
    let melee = 450;
    let def =
        |name: &str, damage: i64, range: i32| AbilityDef::instant(ability(name), damage, range);
    let mut attack = def(BASIC_ATTACK, 600, melee);
    attack.builds = 50;
    let mut strike = def("demo.strike", 1_200, melee);
    strike.builds = 100;
    let mut slam = def("demo.slam", 4_000, melee);
    slam.cost = 300;
    let mut bleed = def("demo.bleed", 500, 1_000);
    bleed.debuff = Some((ability("demo.bleeding"), 15_000));
    bleed.attack = Attack::Ranged;
    bleed.damage_type = DamageType::Internal;
    let mut charge = def("demo.charge", 2_500, 3_000);
    charge.cooldown = 15_000;
    let mut blast = def("demo.blast", 5_000, 3_000);
    blast.activation = Some(Activation::Cast { ms: 1_500 });
    blast.attack = Attack::Force;
    blast.damage_type = DamageType::Kinetic;
    blast.interruptible = true;
    let mut kick = def("demo.kick", 300, melee);
    kick.on_gcd = false;
    kick.cooldown = 10_000;
    kick.interrupts = 4_000;
    // Enemies.
    let mut slash = def(FOE_SLASH, 900, 350);
    slash.cooldown = 2_500;
    let mut heavy = def(FOE_HEAVY, 4_500, 350);
    heavy.activation = Some(Activation::Cast { ms: 1_400 });
    heavy.defence = Defence::Staggers;
    heavy.cooldown = 9_000;
    let mut bolt = def(FOE_BOLT, 700, 2_000);
    bolt.attack = Attack::Ranged;
    bolt.damage_type = DamageType::Energy;
    bolt.cooldown = 2_000;
    let mut zap = def(FOE_ZAP, 3_500, 2_000);
    zap.activation = Some(Activation::Cast { ms: 2_000 });
    zap.defence = Defence::Unblockable;
    zap.attack = Attack::Force;
    zap.damage_type = DamageType::Internal;
    zap.interruptible = true;
    zap.cooldown = 12_000;
    w.abilities = vec![
        attack, strike, slam, bleed, charge, blast, kick, slash, heavy, bolt, zap,
    ];
    (w, rotation::parse(DEMO_ROTATION).expect("demo rotation"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spaces_agree() {
        assert_eq!(to_bevy([100, 200, 50]), Vec3::new(1.0, 0.5, -2.0));
        assert_eq!(from_bevy(Vec3::new(1.0, 0.5, -2.0)), [100.0, 200.0, 50.0]);
        // Facing forward, the stick's forward is the sim's +y.
        let (x, y) = camera_relative(0.0, 1.0, 0.0);
        assert!(x.abs() < 1e-6 && (y - 1.0).abs() < 1e-6);
        // Turned a quarter right, forward becomes +x.
        let (x, y) = camera_relative(0.0, 1.0, std::f32::consts::FRAC_PI_2);
        assert!((x - 1.0).abs() < 1e-6 && y.abs() < 1e-6);
    }

    #[test]
    fn camera_stands_behind() {
        let rig = Rig {
            pitch: 0.0,
            ..Rig::default()
        };
        let (eye, look) = camera_pose(&rig, Vec3::ZERO);
        assert!(eye.z > 0.0, "behind the character (Bevy's forward is -z)");
        assert!(look.z < eye.z);
    }

    #[test]
    fn keys_and_buttons() {
        assert_eq!(key_name(KeyCode::KeyW), "KeyW");
        assert_eq!(key_name(KeyCode::Digit1), "Digit1");
        assert_eq!(
            pad_button(GamepadButton::LeftTrigger),
            Some(input::PadButton::LeftBumper)
        );
        assert_eq!(pad_button(GamepadButton::LeftTrigger2), None);
    }

    #[test]
    fn a_missing_area_or_arrival_keeps_the_practice_arena() {
        let mut area = Area {
            rooms: vec!["cockpit".into()],
            assets: vec![],
            paths: vec![],
            name: "ship".into(),
            id: 5,
        };
        assert!(!area_in_play(None));
        assert!(!area_in_play(Some(&area)), "no arrival path");
        area.paths.push(fmt_swtor::area::Path {
            id: 1,
            name: "Arrival_Jedi_Knight".into(),
            fqn: String::new(),
            color: [1.0; 4],
            circular: false,
            smooth: false,
            points: vec![fmt_swtor::area::PathPoint {
                id: 2,
                position: [0.0; 3],
                rotation: [0.0; 3],
            }],
        });
        assert!(area_in_play(Some(&area)));
    }

    #[test]
    fn area_report_names_the_spawn_and_every_room() {
        use fmt_swtor::area::{Path, PathPoint};
        let area = Area {
            rooms: vec!["cockpit".into(), "commons".into()],
            assets: vec![],
            paths: vec![Path {
                id: 1,
                name: "Arrival_Jedi_Knight".into(),
                fqn: String::new(),
                color: [1.0; 4],
                circular: false,
                smooth: false,
                points: vec![PathPoint {
                    id: 2,
                    position: [12.0, 1.5, -3.0],
                    rotation: [0.0, std::f32::consts::FRAC_PI_2, 0.0],
                }],
            }],
            name: "ship".into(),
            id: 5,
        };
        let report = area_play_report(&area);
        assert!(report.contains("Arrival_Jedi_Knight"), "{report}");
        assert!(report.contains("cockpit, commons"), "{report}");
        assert!(report.contains("12.0, 1.5, -3.0"), "{report}");
        assert!(report.contains("90.0 deg"), "{report}");
    }

    #[test]
    fn demo_rotation_uses_known_abilities() {
        let (w, p) = demo_world();
        for r in &p.rules {
            assert!(w.ability(r.ability).is_some());
        }
    }
}
