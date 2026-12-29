//! `tor lamps <area id>`: the lights an area's rooms place, printed without
//! a window.
//!
//! Every lamp is an instance of the engine's own `\engine\light.lit` asset,
//! and the instance's properties say what the light is: its colour, its
//! strength, the ramp it shines with and the curve its light falls off
//! along. The viewer turns these into point lights, so this report and a run
//! read the same instances.

use std::collections::{BTreeMap, BTreeSet};

use swtor_world::lighting::{self, Lamp};
use tor_vfs::Install;

pub fn show(install: &Install, id: &str) {
    match lighting::lamps(install, id) {
        Ok(lamps) => {
            for line in report(&lamps) {
                println!("{line}");
            }
            // The lamps placeable records place (floodlights, lit
            // terminals), which the viewer adds to the rooms' own.
            if let Ok(parsed) = swtor_world::areas::ParsedArea::read(install, id) {
                let catalog = swtor_world::catalog::PrototypeCatalog::new(install);
                let source = swtor_world::catalog::InstallSource {
                    catalog: &catalog,
                    install,
                };
                let (placed, problems) =
                    swtor_story::placeables::placeable_lamps_from(&parsed, &source);
                println!("placeable lamps:");
                for line in report(&placed) {
                    println!("  {line}");
                }
                for lamp in &placed {
                    println!(
                        "    {} at ({:.1}, {:.1}, {:.1}) type {:?} shadows {} shadow angle {:?} characters {}",
                        lamp.room,
                        lamp.position[0],
                        lamp.position[1],
                        lamp.position[2],
                        lamp.light_type,
                        lamp.casts_shadows,
                        lamp.shadow_angle,
                        lamp.do_characters,
                    );
                }
                if !problems.is_empty() {
                    println!("  {} placeable spawners could not be read", problems.len());
                }
            }
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

/// The lamps' shared settings first, then every lamp where it hangs.
pub fn report(lamps: &[Lamp]) -> Vec<String> {
    let mut out = Vec::new();
    let rooms: BTreeSet<&str> = lamps.iter().map(|lamp| lamp.room.as_str()).collect();
    out.push(format!("{} lamps in {} rooms", lamps.len(), rooms.len()));
    if lamps.is_empty() {
        return out;
    }
    out.push(tally(
        "colours",
        lamps.iter().map(|lamp| colour_text(lamp.colour)),
    ));
    out.push(tally(
        "strengths",
        lamps.iter().map(|lamp| format!("{:.2}", lamp.intensity)),
    ));
    out.push(tally(
        "ramps",
        lamps.iter().map(|lamp| named(lamp.profile.as_deref())),
    ));
    out.push(tally(
        "falloffs",
        lamps.iter().map(|lamp| named(lamp.falloff.as_deref())),
    ));
    out.push(tally(
        "turns",
        lamps.iter().map(|lamp| {
            format!(
                "{:.0},{:.0},{:.0}",
                lamp.rotation[0], lamp.rotation[1], lamp.rotation[2]
            )
        }),
    ));
    for room in rooms {
        let here: Vec<&Lamp> = lamps.iter().filter(|lamp| lamp.room == room).collect();
        let low = here
            .iter()
            .map(|lamp| lamp.position[2])
            .fold(f32::INFINITY, f32::min);
        let high = here
            .iter()
            .map(|lamp| lamp.position[2])
            .fold(f32::NEG_INFINITY, f32::max);
        out.push(format!(
            "  {room}: {} lamps, hanging at z {low:.1} to {high:.1} m",
            here.len()
        ));
        for lamp in &here {
            out.push(format!(
                "    ({:.1}, {:.1}, {:.1}) reach {:.1} m turn ({:.0}, {:.0}, {:.0}) colour {} strength {:.2} ramp {} falloff {}",
                lamp.position[0],
                lamp.position[1],
                lamp.position[2],
                lamp.range,
                lamp.rotation[0],
                lamp.rotation[1],
                lamp.rotation[2],
                colour_text(lamp.colour),
                lamp.intensity,
                named(lamp.profile.as_deref()),
                named(lamp.falloff.as_deref())
            ));
        }
    }
    out
}

fn colour_text(colour: [f32; 3]) -> String {
    format!("{:.2},{:.2},{:.2}", colour[0], colour[1], colour[2])
}

fn named(name: Option<&str>) -> String {
    name.unwrap_or("none").to_string()
}

/// One line counting each distinct value, in key order.
fn tally(label: &str, values: impl Iterator<Item = String>) -> String {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for value in values {
        *counts.entry(value).or_default() += 1;
    }
    let parts: Vec<String> = counts
        .iter()
        .map(|(value, count)| format!("{value} in {count}"))
        .collect();
    format!("  {label}: {}", parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lamp(room: &str, at: [f32; 3], strength: f32, ramp: &str) -> Lamp {
        Lamp {
            room: room.into(),
            position: at,
            range: lighting::DEFAULT_LAMP_RANGE,
            half_extents: [lighting::DEFAULT_LAMP_RANGE; 3],
            colour: [1.0, 0.8, 0.7],
            intensity: strength,
            profile: Some(ramp.into()),
            falloff: Some("art/lights/falloff_exponential".into()),
            lens: None,
            rotation: [0.0; 3],
            light_type: lighting::LightType::Spot,
            inner_angle: None,
            outer_angle: None,
            shadow_angle: None,
            shadow_dead_zone: 0.01,
            shadow_depth_bias_modifier: 0.0,
            range_factor: 1.0,
            source_offset: 0.0,
            casts_shadows: false,
            restrict_to_room: false,
            reflect: false,
            do_bump: true,
            do_specular: true,
            do_heightmaps: true,
            do_granny: true,
            do_characters: true,
            do_speed_tree: true,
            do_water: true,
            aux_enum_3bit: 0,
            secondary_colour: None,
        }
    }

    #[test]
    fn the_report_counts_each_room_and_what_the_lamps_share() {
        let lamps = [
            lamp(
                "commons",
                [1.0, 2.0, 2.4],
                1.5,
                "art/lights/fill_235_210_207",
            ),
            lamp(
                "commons",
                [3.0, 4.0, 2.6],
                1.0,
                "art/lights/fill_235_210_207",
            ),
            lamp("cargo", [0.0, 0.0, 2.2], 1.5, "art/lights/fill_235_210_207"),
        ];
        let lines = report(&lamps);
        assert_eq!(lines[0], "3 lamps in 2 rooms");
        assert!(
            lines
                .iter()
                .any(|line| line.contains("1.00 in 1, 1.50 in 2")),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains("commons: 2 lamps, hanging at z 2.4 to 2.6 m")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|line| line
                == "    (0.0, 0.0, 2.2) reach 12.0 m turn (0, 0, 0) colour 1.00,0.80,0.70 strength 1.50 ramp art/lights/fill_235_210_207 falloff art/lights/falloff_exponential"),
            "{lines:?}"
        );
    }

    #[test]
    fn an_area_with_no_lamps_says_so() {
        assert_eq!(report(&[]), ["0 lamps in 0 rooms"]);
    }
}
