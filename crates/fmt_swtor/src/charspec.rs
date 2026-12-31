//! Character specification files (`! Character Specification for <name>`).
//!
//! The specifications of doors, ships and other objects can say `Mag
//! Specification` instead. Some have no such line and start with a section
//! that has no name (`[]`).
//!
//! These text files name a body's `.dyc` model, animation folder, animation
//! metadata XMLs, Morpheme library (`.mph`), cue list (`.amx`), and the four
//! movement speeds.

use std::collections::BTreeMap;

use crate::mat::decode_text;
pub use crate::rules::{DynamicCharacterSpec, parse_dyc_spec};

/// A parsed character specification.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CharacterSpec {
    /// Skeleton or spec name from the `! Character Specification for ...` header.
    /// A file without that line has the skeleton of its model: `lift.dyc` goes
    /// with `lift_skeleton`, as in every file that has the line.
    pub skeleton: String,
    pub model: Option<String>,
    pub behavior: Option<String>,
    pub gender: Option<String>,
    pub anim_network_folder: Option<String>,
    pub anim_metadata_fqn: Vec<String>,
    pub anim_body_type: Option<String>,
    pub anim_network_prefix: Option<String>,
    pub anim_network_type: Option<String>,
    pub anim_inputs: Vec<(String, String)>,
    pub anim_move_speed_slow: Option<f32>,
    pub anim_move_speed_med: Option<f32>,
    pub anim_move_speed_normal: Option<f32>,
    pub anim_move_speed_fast: Option<f32>,
    pub anim_move_speed_back: Option<f32>,
    pub anim_move_speed_run: Option<f32>,
    pub anim_library_fqn: Option<String>,
    pub anim_share_metadata_fqn: Option<String>,
    /// All `key=value` entries under `[PARTS]` (and any other section).
    pub parts: BTreeMap<String, String>,
}

impl CharacterSpec {
    /// Returns `AnimNetworkFolder` normalised to an install VFS path without
    /// a trailing slash (for example `"/resources/anim/droid/battle"`).
    pub fn anim_folder_path(&self) -> Option<String> {
        let raw = self.anim_network_folder.as_deref()?.trim();
        if raw.is_empty() {
            return None;
        }
        Some(normalise_resource_path(raw))
    }

    /// Returns each `AnimMetadataFqn` entry normalised to an install VFS path
    /// (for example `"/resources/anim/humanoid/am_humanoid.xml"`).
    pub fn anim_metadata_paths(&self) -> Vec<String> {
        self.anim_metadata_fqn
            .iter()
            .map(|p| normalise_resource_path(p))
            .filter(|p| !p.is_empty())
            .collect()
    }

    /// Returns the install VFS path to this spec's skeleton `.gr2` file.
    pub fn skeleton_path(&self) -> Option<String> {
        let name = self.skeleton.trim();
        if name.is_empty() {
            return None;
        }
        let stem = name.strip_suffix(".gr2").unwrap_or(name);
        Some(format!(
            "/resources/art/dynamic/spec/{}.gr2",
            stem.to_ascii_lowercase()
        ))
    }

    /// Returns the install VFS path to this spec's `.dyc` dynamic model config.
    pub fn dyc_path(&self) -> Option<String> {
        let raw = self.model.as_deref()?.trim();
        if raw.is_empty() {
            return None;
        }
        if raw.contains('/') || raw.contains('\\') {
            let path = normalise_resource_path(raw);
            return (!path.is_empty()).then_some(path);
        }
        let lower = raw.to_ascii_lowercase();
        let file = if lower.ends_with(".dyc") {
            lower
        } else {
            format!("{lower}.dyc")
        };
        Some(format!("/resources/art/dynamic/spec/{file}"))
    }

    /// Returns the default install VFS path to a body type's `.dyc` config.
    pub fn dyc_path_for_body(body_type: &str) -> String {
        let trimmed = body_type.trim().to_ascii_lowercase();
        let stem = trimmed.strip_suffix(".dyc").unwrap_or(&trimmed);
        format!("/resources/art/dynamic/spec/{stem}.dyc")
    }

    /// Returns `Some(true)` for Female, `Some(false)` for Male, and `None`
    /// for Unisex or unspecified.
    pub fn is_female(&self) -> Option<bool> {
        let g = self.gender.as_deref()?.trim();
        if g.eq_ignore_ascii_case("female") {
            Some(true)
        } else if g.eq_ignore_ascii_case("male") {
            Some(false)
        } else {
            None
        }
    }

    /// Returns whether this character spec describes a humanoid rig.
    pub fn is_humanoid(&self) -> bool {
        self.anim_network_prefix
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case("humanoid"))
            || self
                .anim_body_type
                .as_deref()
                .is_some_and(|b| b.eq_ignore_ascii_case("humanoid"))
    }

    /// Returns the ratio of backpedal speed to medium run speed when both
    /// are present and positive.
    pub fn backpedal_share(&self) -> Option<f32> {
        let back = self.anim_move_speed_back?;
        let med = self.anim_move_speed_med.or(self.anim_move_speed_normal)?;
        if med > 0.0 && back >= 0.0 {
            Some(back / med)
        } else {
            None
        }
    }
}

fn normalise_resource_path(raw: &str) -> String {
    let cleaned = raw
        .trim()
        .replace('\\', "/")
        .trim_matches('/')
        .to_ascii_lowercase();
    if cleaned.is_empty() {
        return String::new();
    }
    if cleaned.starts_with("resources/") {
        format!("/{cleaned}")
    } else {
        format!("/resources/{cleaned}")
    }
}

/// Reads a character specification from raw bytes (UTF-8 or UTF-16LE).
pub fn read(bytes: &[u8]) -> Result<CharacterSpec, String> {
    let text = decode_text(bytes).map_err(|e| e.0)?;
    parse(&text)
}

/// Parses a character specification from text.
pub fn parse(text: &str) -> Result<CharacterSpec, String> {
    const TITLES: [&str; 2] = ["Character Specification for", "Mag Specification for"];
    let title = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map_while(|line| line.strip_prefix('!'))
        .find_map(|rest| {
            let rest = rest.trim();
            TITLES.iter().find_map(|title| rest.strip_prefix(title))
        });
    let untitled = || {
        let first = text.lines().map(str::trim).find(|line| !line.is_empty())?;
        let model = text.lines().find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "Model").then(|| value.trim())
        })?;
        let name = model.rsplit(['/', '\\']).next()?;
        let (stem, kind) = name.rsplit_once('.')?;
        (first == "[]" && !stem.is_empty() && kind.eq_ignore_ascii_case("dyc"))
            .then(|| format!("{stem}_skeleton"))
    };
    let skeleton = title
        .map(|name| name.trim().to_string())
        .or_else(untitled)
        .ok_or_else(|| "not a character specification".to_string())?;

    let mut spec = CharacterSpec {
        skeleton,
        ..Default::default()
    };

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('!') || line.starts_with('[') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        spec.parts.insert(key.to_string(), val.to_string());
        match key {
            "Model" => spec.model = Some(val.to_string()),
            "Behavior" => spec.behavior = Some(val.to_string()),
            "Gender" => spec.gender = Some(val.to_string()),
            "AnimNetworkFolder" => spec.anim_network_folder = Some(val.to_string()),
            "AnimMetadataFqn" => {
                spec.anim_metadata_fqn = val
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            "AnimBodyType" => spec.anim_body_type = Some(val.to_string()),
            "AnimNetworkPrefix" => spec.anim_network_prefix = Some(val.to_string()),
            "AnimNetworkType" => spec.anim_network_type = Some(val.to_string()),
            "AnimInputs" => {
                for pair in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    if let Some((ik, iv)) = pair.split_once(':') {
                        spec.anim_inputs
                            .push((ik.trim().to_string(), iv.trim().to_string()));
                    }
                }
            }
            "AnimMoveSpeedSlow" => spec.anim_move_speed_slow = val.parse().ok(),
            "AnimMoveSpeedMed" => spec.anim_move_speed_med = val.parse().ok(),
            "AnimMoveSpeedNormal" => spec.anim_move_speed_normal = val.parse().ok(),
            "AnimMoveSpeedFast" => spec.anim_move_speed_fast = val.parse().ok(),
            "AnimMoveSpeedBack" => spec.anim_move_speed_back = val.parse().ok(),
            "AnimMoveSpeedRun" => spec.anim_move_speed_run = val.parse().ok(),
            "AnimLibraryFqn" => spec.anim_library_fqn = Some(val.to_string()),
            "AnimShareMetadataFqn" => spec.anim_share_metadata_fqn = Some(val.to_string()),
            _ => {}
        }
    }

    Ok(spec)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
! Character Specification for acklay_skeleton
!
Version=2
[PARTS]
    Model=acklay.dyc
    Behavior=PlayerCharacterBWA
    Gender=Unisex
    AnimNetworkFolder=anim\\creature\\acklay\\
    AnimMetadataFqn=anim\\creature\\am_creature.xml,anim\\creature\\am_acklay.xml
    AnimBodyType=Acklay
    AnimNetworkPrefix=creature
    AnimNetworkType=CreatureCombatant
    AnimInputs=LocomotionStrafes:Yes
    AnimMoveSpeedFast=0.84
    AnimLibraryFqn=anim\\creature\\acklay\\anim_library.mph
    AnimShareMetadataFqn=anim\\creature\\acklay\\anim_sharing.mph.amx
";

    #[test]
    fn parses_acklay_character_spec() {
        let s = read(SAMPLE.as_bytes()).unwrap();
        assert_eq!(s.skeleton, "acklay_skeleton");
        assert_eq!(s.model.as_deref(), Some("acklay.dyc"));
        assert_eq!(s.anim_body_type.as_deref(), Some("Acklay"));
        assert_eq!(s.anim_metadata_fqn.len(), 2);
        assert_eq!(
            s.anim_inputs,
            vec![("LocomotionStrafes".to_string(), "Yes".to_string())]
        );
        assert_eq!(s.anim_move_speed_fast, Some(0.84));
        assert_eq!(
            s.anim_library_fqn.as_deref(),
            Some("anim\\creature\\acklay\\anim_library.mph")
        );
        assert_eq!(
            s.anim_folder_path().as_deref(),
            Some("/resources/anim/creature/acklay")
        );
        assert_eq!(
            s.anim_metadata_paths(),
            vec![
                "/resources/anim/creature/am_creature.xml",
                "/resources/anim/creature/am_acklay.xml",
            ]
        );
        assert_eq!(
            s.skeleton_path().as_deref(),
            Some("/resources/art/dynamic/spec/acklay_skeleton.gr2")
        );
        assert_eq!(
            s.dyc_path().as_deref(),
            Some("/resources/art/dynamic/spec/acklay.dyc")
        );
        assert_eq!(
            CharacterSpec::dyc_path_for_body("bfn"),
            "/resources/art/dynamic/spec/bfn.dyc"
        );
        assert_eq!(s.is_female(), None);
        assert!(!s.is_humanoid());
    }

    #[test]
    fn an_object_s_specification_can_have_another_title_or_none() {
        let titled = "!\r\n! Mag Specification for gate_skeleton\r\n!\r\n  Model=gate.dyc\r\n  \
                      Mesh=art\\dynamic\\mags\\gate.gr2\r\n";
        let spec = parse(titled).unwrap();
        assert_eq!(spec.skeleton, "gate_skeleton");
        assert_eq!(spec.model.as_deref(), Some("gate.dyc"));
        assert_eq!(spec.parts["Mesh"], "art\\dynamic\\mags\\gate.gr2");

        let untitled = "[]\r\nVersion=1\r\n[PARTS]\r\nModel=smalldoor.dyc\r\nAnimNetworkPrefix=placeable_openclose\r\n";
        let spec = parse(untitled).unwrap();
        assert_eq!(spec.skeleton, "smalldoor_skeleton");
        assert_eq!(
            spec.anim_network_prefix.as_deref(),
            Some("placeable_openclose")
        );

        for other in ["", "[]\nVersion=1\n", "Model=a.dyc\n", "[]\nModel=a.gr2\n"] {
            assert!(parse(other).is_err(), "{other:?}");
        }
    }

    #[test]
    fn parses_real_header_with_leading_bang_and_speeds() {
        let real = "\
!
! Character Specification for bmanew_skeleton
!
Version=2
[PARTS]
    Model=bmanew.dyc
    Gender=Male
    AnimNetworkFolder=anim\\humanoid\\bmanew\\
    AnimMetadataFqn=anim\\humanoid\\am_humanoid.xml
    AnimBodyType=Humanoid
    AnimNetworkPrefix=humanoid
    AnimMoveSpeedFast=0.84
    AnimMoveSpeedMed=0.6
    AnimMoveSpeedSlow=0.15
    AnimMoveSpeedBack=0.36
";
        let s = read(real.as_bytes()).unwrap();
        assert_eq!(s.skeleton, "bmanew_skeleton");
        assert_eq!(s.is_female(), Some(false));
        assert!(s.is_humanoid());
        assert_eq!(s.anim_move_speed_med, Some(0.6));
        assert_eq!(s.anim_move_speed_back, Some(0.36));
        assert!((s.backpedal_share().unwrap() - 0.6).abs() < 1e-6);
    }
}
