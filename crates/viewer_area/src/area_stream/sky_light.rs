//! The light of the models in a sky room.
//!
//! Only a model with the `Skydome` material is a painted picture that is drawn
//! as it is. A sky's mountains and planets use the materials of the world, and
//! the lighting scheme of the sky room lights them.

use std::collections::HashMap;

use bevy::prelude::*;
use swtor_world::areas::ParsedArea;
use swtor_world::lighting::{Lighting, named, profiles_of, ramp_2d};
use viewer::skydome::SkydomeBloomParams;
use viewer::uber::SwtorRoomHandle;
use viewer::world_surface::SurfaceKind;
use viewer_lighting::{build_zone_lighting_uniform, build_zone_ramp_pixels};

/// How much further apart two models stand when they get fog of their own.
const FOG_STEP: f32 = 1.1;

/// The first id given to the environment blends of sky rooms. The area's own
/// ids are small counting numbers.
pub const SKY_BLEND_IDS: u32 = 0x8000_0000;

/// The scheme that lights the sky room `room`: the one its file names, or the
/// one with the room's own name. `None` when the area has neither.
pub fn sky_scheme(parsed: &ParsedArea, room: &str) -> Option<Lighting> {
    let at = parsed
        .rooms
        .iter()
        .position(|(name, _)| name.eq_ignore_ascii_case(room))?;
    let profiles = profiles_of(&parsed.area_bytes).ok()?;
    let scheme = parsed.room_schemes.get(at).and_then(|name| name.as_deref());
    scheme
        .and_then(|name| named(&profiles, name))
        .or_else(|| named(&profiles, room))
        .map(Lighting::of)
}

/// Whether the light of a sky room falls on `material`. The painted materials
/// glow by themselves. A see-through part keeps its flat look, because the
/// world's shader cannot sort it behind the world. `Rock` lays its colour
/// along the world's axes, and a sky moves along them with the camera.
pub fn takes_sky_light(
    library: &viewer::materials::Library,
    handle: &Handle<StandardMaterial>,
    material: &StandardMaterial,
) -> bool {
    let special = library.is_skydome(handle)
        || library.is_glass(handle)
        || library.is_ice(handle)
        || library.is_vegetation(handle)
        || library.opacity_fade(handle).is_some();
    !special
        && !material.unlit
        && !super::is_see_through(material.alpha_mode)
        && viewer::world_surface::surface(handle.id())
            .is_some_and(|s| matches!(s.kind, SurfaceKind::Plain | SurfaceKind::Scrolling))
}

/// `scheme` as it looks `distance` metres from the sky's camera, with `tint`
/// laid over it: the sky fog colour of an environment region and the share it
/// covers.
///
/// The sky is drawn many times larger than its data places it, so the shader
/// cannot measure its fog. The fog is worked out here for the authored
/// distance, and the shader then lays it on evenly. It still changes towards
/// the zenith, as the scheme asks.
fn air_at(scheme: &Lighting, distance: f32, tint: [f32; 4]) -> Lighting {
    // The scheme measures in units of ten metres.
    let away = distance * 0.1;
    let share = |from: f32, over: f32| ((away - from) / over.max(1e-3)).clamp(0.0, 1.0);
    let low = scheme.fog_min.clamp(0.0, 1.0);
    let high = scheme.fog_max.clamp(0.0, 1.0);
    let amount = share(0.0, scheme.fog_start) * low
        + share(scheme.fog_start, scheme.fog_ramp) * (high - low).max(0.0);
    let (colour, sky, boost) = if scheme.is_two_color_fog {
        let from = scheme.fog_colors_start;
        let t = share(from, scheme.fog_colors_end - from);
        let [near, far] = [scheme.fog_colour_near, scheme.fog_colour_far];
        let colour = std::array::from_fn(|i| near[i] + (far[i] - near[i]) * t);
        (colour, scheme.fog_colour_sky, scheme.fog_sky_boost)
    } else {
        (scheme.fog_colour_near, scheme.fog_colour_near, 1.0)
    };
    let up = (amount * boost.max(0.0)).clamp(0.0, 1.0);

    // The tint covers the finished picture, fog and all.
    let cover = tint[3].clamp(0.0, 1.0);
    let covered = |fog: f32| 1.0 - (1.0 - fog) * (1.0 - cover);
    let mixed = |colour: [f32; 3], fog: f32| -> [f32; 3] {
        let all = covered(fog);
        if all <= 0.0 {
            return colour;
        }
        std::array::from_fn(|i| (colour[i] * fog * (1.0 - cover) + tint[i] * cover) / all)
    };
    let ground = mixed(colour, amount);
    let all = covered(amount);
    Lighting {
        fog_start: 0.1,
        fog_ramp: 0.1,
        fog_min: all,
        fog_max: all,
        fog_colour: ground,
        fog_colour_near: ground,
        fog_colour_far: ground,
        fog_colour_sky: mixed(sky, up),
        fog_sky_boost: if all > 0.0 { covered(up) / all } else { 1.0 },
        is_two_color_fog: true,
        // The sun of the world does not shine into the sky, and neither do
        // its clouds.
        shadows: false,
        scrolling: swtor_world::lighting::ScrollingLight {
            enabled: false,
            ..scheme.scrolling.clone()
        },
        ..scheme.clone()
    }
}

/// How far from the sky's camera a model stands, in metres. A ring of
/// mountains round the camera stands as far off as it reaches.
pub fn model_distance(anchor: Vec3, min: [f32; 3], max: [f32; 3]) -> f32 {
    let (min, max) = (Vec3::from(min), Vec3::from(max));
    let flat = |v: Vec3| Vec2::new(v.x, v.z);
    let middle = flat((min + max) * 0.5 - anchor).length();
    let reach = (flat(max - min) * 0.5).max_element();
    middle.max(reach)
}

/// The light one distance of a sky room gets.
struct SkyRamp {
    scheme: Lighting,
    distance: f32,
    shadow: Option<Vec<[f32; 3]>>,
    lit: Option<Vec<[f32; 3]>>,
    ramp: Handle<Image>,
}

impl SkyRamp {
    fn pixels(&self, tint: [f32; 4]) -> Vec<u8> {
        build_zone_ramp_pixels(
            &air_at(&self.scheme, self.distance, tint),
            self.shadow.as_deref(),
            self.lit.as_deref(),
        )
    }
}

/// The ramps of the area's sky rooms, kept to follow the environment region.
#[derive(Resource, Default)]
pub struct SkyRamps(Vec<SkyRamp>);

/// A scheme with the two rows of its illumination ramp.
type LoadedScheme = (Lighting, Option<Vec<[f32; 3]>>, Option<Vec<[f32; 3]>>);

/// Makes the light of the sky rooms while the area is built.
#[derive(Default)]
pub struct SkyLights {
    schemes: HashMap<String, Option<LoadedScheme>>,
    made: HashMap<(String, i32), SwtorRoomHandle>,
    pub ramps: SkyRamps,
}

impl SkyLights {
    /// The light for a model `distance` metres from the camera of the sky
    /// room `room`. `None` when the room has no lighting scheme.
    pub fn light(
        &mut self,
        parsed: &ParsedArea,
        files: &dyn swtor_world::materials::Files,
        room: &str,
        distance: f32,
        outdoor: &SwtorRoomHandle,
        images: &mut Assets<Image>,
    ) -> Option<SwtorRoomHandle> {
        let (scheme, shadow, lit) = self
            .schemes
            .entry(room.to_ascii_lowercase())
            .or_insert_with(|| {
                let scheme = sky_scheme(parsed, room)?;
                let rows = scheme
                    .illumination_map
                    .as_deref()
                    .and_then(|name| ramp_2d(files, name).ok());
                let (shadow, lit) = rows.map(|[shadow, lit]| (shadow, lit)).unzip();
                Some((scheme, shadow, lit))
            })
            .as_ref()?;
        let step = distance.max(1.0).log(FOG_STEP).round() as i32;
        let key = (room.to_ascii_lowercase(), step);
        if let Some(made) = self.made.get(&key) {
            return Some(made.clone());
        }
        let mut ramp = SkyRamp {
            scheme: scheme.clone(),
            distance,
            shadow: shadow.clone(),
            lit: lit.clone(),
            ramp: Handle::default(),
        };
        let air = air_at(&ramp.scheme, distance, [0.0; 4]);
        ramp.ramp = images.add(viewer::uber::make_ramp_image(ramp.pixels([0.0; 4])));
        let handle = SwtorRoomHandle {
            ramp: ramp.ramp.clone(),
            lighting: images.add(build_zone_lighting_uniform(&air).to_image()),
            cloud_texture: outdoor.cloud_texture.clone(),
            cloud_mask_texture: outdoor.cloud_mask_texture.clone(),
        };
        self.ramps.0.push(ramp);
        self.made.insert(key, handle.clone());
        Some(handle)
    }
}

/// Lays the sky fog colour of the active environment region over the lit
/// models of the sky. The sky dome's own shader does it for the painted ones.
pub fn tint_sky_ramps(
    params: Res<SkydomeBloomParams>,
    ramps: Option<Res<SkyRamps>>,
    mut images: ResMut<Assets<Image>>,
    mut written: Local<[f32; 4]>,
) {
    let Some(ramps) = ramps else {
        return;
    };
    // New ramps are made without a tint.
    if ramps.is_added() || ramps.is_changed() {
        *written = [0.0; 4];
    }
    if *written == params.fog_tint {
        return;
    }
    for ramp in &ramps.0 {
        let pixels = ramp.pixels(params.fog_tint);
        if let Some(mut image) = images.get_mut(&ramp.ramp)
            && let Some(data) = image.data.as_mut()
            && data.len() == pixels.len()
        {
            data.copy_from_slice(&pixels);
        }
    }
    *written = params.fog_tint;
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_world::lighting::Profile;

    /// What a scheme's settings text says, in the file's own form.
    fn scheme(settings: &[(&str, &str)]) -> Lighting {
        let mut text = format!("~0|{}|", settings.len());
        for (key, value) in settings {
            text += &format!("{}|{key}|{}|{value}|", key.len(), value.len());
        }
        Lighting::of(&Profile::read("skyscene", &text).expect("a scheme"))
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-3)
    }

    /// Tython's sky: thick fog at the horizon, and none overhead.
    #[test]
    fn a_skys_fog_is_measured_at_its_authored_size() {
        let tython = scheme(&[
            ("static_fog_min", "1"),
            ("static_fog_max", "1"),
            ("static_fog_start", "4"),
            ("static_fog_ramp", "10"),
            (
                "static_fog_colors",
                "#0.871,0.94,0.989,1|#0.338,0.488,0.563,1",
            ),
            ("static_fog_color_sky", "#0.611,0.849,0.774,0"),
        ]);
        let air = air_at(&tython, 300.0, [0.0; 4]);
        assert_eq!((air.fog_min, air.fog_max), (1.0, 1.0));
        assert!(close(air.fog_colour_near, [0.338, 0.488, 0.563]));
        assert_eq!(air.fog_sky_boost, 0.0);
        // Half way to where the fog begins, half of it is there.
        assert!((air_at(&tython, 20.0, [0.0; 4]).fog_max - 0.5).abs() < 1e-3);

        // Fog that starts behind the model leaves it alone, also when the sky
        // is drawn many times larger.
        let clear = scheme(&[
            ("static_fog_max", "0.8"),
            ("static_fog_start", "50"),
            ("static_fog_ramp", "10"),
        ]);
        assert_eq!(air_at(&clear, 300.0, [0.0; 4]).fog_max, 0.0);
    }

    #[test]
    fn a_regions_sky_colour_covers_the_fog_too() {
        let clear = scheme(&[("static_fog_max", "0")]);
        let air = air_at(&clear, 300.0, [1.0, 0.0, 0.0, 0.25]);
        assert!((air.fog_max - 0.25).abs() < 1e-6);
        assert!(close(air.fog_colour_near, [1.0, 0.0, 0.0]));
        assert!((air.fog_sky_boost - 1.0).abs() < 1e-6);

        let half = scheme(&[
            ("static_fog_min", "0.5"),
            ("static_fog_max", "0.5"),
            ("static_fog_start", "1"),
            ("static_fog_colors", "#0,0,1,1"),
        ]);
        let air = air_at(&half, 300.0, [1.0, 0.0, 0.0, 0.5]);
        assert!((air.fog_max - 0.75).abs() < 1e-3);
        assert!(close(air.fog_colour_near, [2.0 / 3.0, 0.0, 1.0 / 3.0]));
    }

    #[test]
    fn a_ring_of_mountains_stands_as_far_off_as_it_reaches() {
        let anchor = Vec3::new(0.0, -1000.0, 0.0);
        let ring = model_distance(anchor, [-300.0, -1010.0, -280.0], [300.0, -900.0, 280.0]);
        assert_eq!(ring, 300.0);
        let peak = model_distance(anchor, [390.0, -1010.0, -10.0], [410.0, -900.0, 10.0]);
        assert_eq!(peak, 400.0);
    }
}
