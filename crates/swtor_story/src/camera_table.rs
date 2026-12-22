//! The conversation camera table (`cnvcameratable`): how the game frames an
//! automatic shot (`auto.CLOSE_UP`, `auto.OVER_THE_SHOULDER`, ...).
//!
//! The table is one game object holding rows of three strings: a key, a
//! value and a designer's note. For each shot type (`CU` close-up, `OTS`
//! over the shoulder, `MS` medium, `MWS` medium wide and `TS` two-shot) it
//! gives a field of view, a camera position and a look-at point. The notes
//! say the field of view is vertical, in degrees, and that the position and
//! the look-at point are offsets from the head bone. Over-the-shoulder,
//! two-shot and medium wide shots also carry "plot points", which give the
//! position, the look-at point and the field of view at several distances
//! between the speaker and the listener.
//!
//! How the offsets are read was settled from the code's own hand-tuned shots,
//! which were matched to the game's video and agree with the table:
//!
//! - One table unit is 10 metres. The close-up sits 0.025 units (25 cm) to
//!   the side, the medium shot 0.036 units (36 cm), and the hand-tuned shots
//!   used 24 cm and 34 cm.
//! - The third number is the distance from the head toward the other actor,
//!   and the first is the distance to the side.
//! - The second number is the height, with a positive value below the head.
//!   With that sign, every shot but the medium wide one looks slightly down,
//!   as the hand-tuned shots do. [verify] the medium wide shot, whose camera
//!   this puts 1.25 m below the head.
//! - The over-the-shoulder camera is placed from the listener's head (its
//!   third number is negative, so it stands behind the listener), and it looks
//!   at the speaker's head. Every other shot is placed from the speaker's head.

use std::collections::HashMap;

use fmt_swtor::gom::fields::{Field, Value};

/// Metres per table unit.
pub const UNIT_METRES: f32 = 10.0;

/// One shot type's framing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShotRule {
    /// The vertical field of view in degrees.
    pub fov: Option<f32>,
    /// The camera's offset from the head, in table units.
    pub position: Option<[f32; 3]>,
    /// The look-at point's offset from the head, in table units.
    pub target: Option<[f32; 3]>,
    /// The field of view by distance between the actors, in metres.
    pub fov_by_distance: Vec<(f32, f32)>,
    /// The camera's offset by distance.
    pub position_by_distance: Vec<(f32, [f32; 3])>,
    /// The look-at point's offset by distance.
    pub target_by_distance: Vec<(f32, [f32; 3])>,
}

impl ShotRule {
    /// The field of view at `distance` metres between the actors.
    pub fn fov_at(&self, distance: f32) -> Option<f32> {
        plot(&self.fov_by_distance, distance, |a, b, t| a + (b - a) * t).or(self.fov)
    }

    /// The camera's offset at `distance`, in table units.
    pub fn position_at(&self, distance: f32) -> Option<[f32; 3]> {
        plot(&self.position_by_distance, distance, lerp3).or(self.position)
    }

    /// The look-at point's offset at `distance`, in table units.
    pub fn target_at(&self, distance: f32) -> Option<[f32; 3]> {
        plot(&self.target_by_distance, distance, lerp3).or(self.target)
    }
}

/// The camera table's shot rules, by the table's own short names (`CU`,
/// `OTS`, `MS`, `MWS`, `TS`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CameraTable {
    pub shots: HashMap<String, ShotRule>,
}

impl CameraTable {
    /// Reads the table from the `cnvcameratable` object's fields. Returns
    /// `None` when no row of three strings is found.
    pub fn from_fields(fields: &[Field]) -> Option<Self> {
        let mut rows = Vec::new();
        for field in fields {
            collect_rows(&field.value, &mut rows);
        }
        if rows.is_empty() {
            return None;
        }
        let mut table = CameraTable::default();
        for (key, value) in rows {
            table.read_row(&key, &value);
        }
        (!table.shots.is_empty()).then_some(table)
    }

    fn read_row(&mut self, key: &str, value: &str) {
        // The longest prefixes come first, so `PlotPointsFOVCamera` is not
        // read as `FOVCamera`.
        const KINDS: [&str; 6] = [
            "PlotPointsPositionCamera",
            "PlotPointsTargetCamera",
            "PlotPointsFOVCamera",
            "PositionCamera",
            "TargetCamera",
            "FOVCamera",
        ];
        let Some((kind, shot)) = KINDS
            .iter()
            .find_map(|k| key.strip_prefix(k).map(|rest| (*k, rest)))
        else {
            return;
        };
        if shot.is_empty() {
            return;
        }
        let rule = self.shots.entry(shot.to_ascii_uppercase()).or_default();
        match kind {
            "FOVCamera" => rule.fov = value.trim().parse().ok(),
            "PositionCamera" => rule.position = vector(value),
            "TargetCamera" => rule.target = vector(value),
            "PlotPointsFOVCamera" => {
                rule.fov_by_distance = points(value, |v| v.trim().parse().ok());
            }
            "PlotPointsPositionCamera" => rule.position_by_distance = points(value, vector),
            "PlotPointsTargetCamera" => rule.target_by_distance = points(value, vector),
            _ => {}
        }
    }

    /// The rule for an `auto.<TYPE>` preset name, such as `CLOSE_UP`.
    pub fn rule_for_preset(&self, preset: &str) -> Option<&ShotRule> {
        let short = match preset {
            "CLOSE_UP" | "EXTREME_CLOSE_UP" => "CU",
            "OVER_THE_SHOULDER" => "OTS",
            "MEDIUM" => "MS",
            "MEDIUM_WIDE" => "MWS",
            "TWO_SHOT" | "WIDE" => "TS",
            _ => return None,
        };
        self.shots.get(short)
    }
}

fn collect_rows(value: &Value, rows: &mut Vec<(String, String)>) {
    match value {
        Value::List(items) => {
            let strings: Vec<&str> = items
                .iter()
                .filter_map(|i| match i {
                    Value::Str(s) => Some(s.as_str()),
                    _ => None,
                })
                .collect();
            if strings.len() >= 2 && strings.len() == items.len() {
                rows.push((strings[0].trim().to_string(), strings[1].to_string()));
            } else {
                for item in items {
                    collect_rows(item, rows);
                }
            }
        }
        Value::Object(fields) => {
            for f in fields {
                collect_rows(&f.value, rows);
            }
        }
        Value::Map(entries) => {
            for (_, v) in entries {
                collect_rows(v, rows);
            }
        }
        _ => {}
    }
}

/// Three comma-separated numbers, such as `-0.087 ,0, -5.15`.
fn vector(text: &str) -> Option<[f32; 3]> {
    let n: Vec<f32> = text
        .split(',')
        .map(|p| p.trim().parse::<f32>())
        .collect::<Result<_, _>>()
        .ok()?;
    (n.len() == 3).then(|| [n[0], n[1], n[2]])
}

/// `distance = value` pairs separated by semicolons, sorted by distance.
fn points<T>(text: &str, read: impl Fn(&str) -> Option<T>) -> Vec<(f32, T)> {
    let mut out: Vec<(f32, T)> = text
        .split(';')
        .filter_map(|p| {
            let (d, v) = p.split_once('=')?;
            Some((d.trim().parse::<f32>().ok()?, read(v)?))
        })
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// The value at `distance`, interpolated between the nearest points and held
/// at the first or last point outside them.
fn plot<T: Copy>(points: &[(f32, T)], distance: f32, mix: impl Fn(T, T, f32) -> T) -> Option<T> {
    let first = points.first()?;
    if distance <= first.0 {
        return Some(first.1);
    }
    for pair in points.windows(2) {
        let (d0, v0) = pair[0];
        let (d1, v1) = pair[1];
        if distance <= d1 {
            let t = if d1 > d0 {
                (distance - d0) / (d1 - d0)
            } else {
                1.0
            };
            return Some(mix(v0, v1, t));
        }
    }
    points.last().map(|p| p.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(k: &str, v: &str) -> Value {
        Value::List(vec![
            Value::Str(k.into()),
            Value::Str(v.into()),
            Value::Str(String::new()),
        ])
    }

    #[test]
    fn reads_rules_and_plot_points() {
        let fields = vec![Field {
            id: 0x4000_0000_0069_c692,
            kind: 0,
            value: Value::List(vec![
                row("FOVCameraCU", "23.5"),
                row("PositionCameraCU", "0.025, -0.001, 0.1"),
                row("PositionCameraOTS", "-0.087 ,0, -5.15"),
                row("PlotPointsFOVCameraOTS", "2 = 14.8; 3 = 13.8; 4 = 15.2"),
                row(
                    "PlotPointsTargetCameraTS",
                    "1.7 = -0.05, 0.075, 0.075; 2 = -0.05, 0.065, 0.103",
                ),
                row("DebugMode", "FALSE"),
            ]),
        }];
        let t = CameraTable::from_fields(&fields).unwrap();
        let cu = t.rule_for_preset("CLOSE_UP").unwrap();
        assert_eq!(cu.fov, Some(23.5));
        assert_eq!(cu.position, Some([0.025, -0.001, 0.1]));
        let ots = t.rule_for_preset("OVER_THE_SHOULDER").unwrap();
        assert_eq!(ots.position, Some([-0.087, 0.0, -5.15]));
        assert_eq!(ots.fov_at(1.0), Some(14.8));
        assert!((ots.fov_at(2.5).unwrap() - 14.3).abs() < 1e-4);
        assert_eq!(ots.fov_at(9.0), Some(15.2));
        let ts = t.rule_for_preset("TWO_SHOT").unwrap();
        let at = ts.target_at(1.85).unwrap();
        assert!((at[1] - 0.07).abs() < 1e-4 && (at[2] - 0.089).abs() < 1e-4);
        assert!(!t.shots.contains_key("DEBUGMODE"));
    }
}
