//! An area's own light rig, read from the settings text its `area.dat`
//! carries: each room's static light model, its front, side and back light
//! colours, how strong they are, and where the key light stands.
//!
//! Section 3 of an `area.dat` is a list of room profiles. Each one is a name
//! and a blob that reads
//!
//! ```text
//! ~0|34|23|diffuse_bloom_intensity|1|0|15|static_light_front|8|#1,1,1,1|
//! ```
//!
//! so after a tilde and two numbers that are not needed to read it, a key
//! comes as its length and its text, then its value as its length and its
//! text, over and over. `tor lights <area id>` prints the whole text.
//!
//! A room's `static_light_model` says how the game lights it. `three_point`
//! rooms are lit by the three colour entries below, with the key light at
//! `light_azimuth` and `light_polar`. `ambient_diffuse` rooms are lit by
//! `static_light_ambient` and `static_light_diffuse`. `textured` rooms are
//! shaded by the baked ramp their `illumination_map` names, and their polar
//! points past the horizon because no sun stands in the room. A profile of
//! another model can still name a ramp, and the game leaves it alone (see
//! [`Lighting::takes_ramp`]). Nothing here guesses a light:
//! a profile with no entry answers `None` and leaves the choice to the
//! caller.

use std::collections::BTreeMap;

use fmt_swtor::area;
use tor_vfs::Install;

use crate::materials::Files;
use crate::spawners::GR2_TO_METRES;

/// One room's settings: the room's name and every key its blob holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    values: BTreeMap<String, String>,
}

impl Profile {
    /// One profile from its name and its setting blob. A blob that does not
    /// open with the tilde marker is not one.
    ///
    /// Keys and values are length-prefixed (`len|bytes|`), so a value that
    /// contains a pipe character (such as a two-colour `static_fog_colors`
    /// gradient `#near|#far`) must be sliced by its declared byte length rather
    /// than split on `|`.
    pub fn read(name: &str, blob: &str) -> Option<Profile> {
        let mut s = blob.trim().strip_prefix('~')?;
        // Skip the marker's own two numbers (`0|<field_count>|`).
        s = s.split_once('|')?.1;
        s = s.split_once('|')?.1;
        let mut values = BTreeMap::new();
        while !s.is_empty() {
            let Some((klen_str, rest)) = s.split_once('|') else {
                break;
            };
            if klen_str.trim().parse::<usize>().is_err() {
                break;
            }
            let Some((key, after_key)) = rest.split_once('|') else {
                break;
            };
            if key.is_empty() {
                break;
            }
            let Some((vlen_str, rest)) = after_key.split_once('|') else {
                break;
            };
            let Ok(vlen) = vlen_str.trim().parse::<usize>() else {
                break;
            };
            let (value, next) = if rest.is_char_boundary(vlen)
                && rest.len() >= vlen
                && (rest.len() == vlen || rest.as_bytes()[vlen] == b'|')
            {
                (&rest[..vlen], rest[vlen..].strip_prefix('|').unwrap_or(""))
            } else if let Some((v, tail)) = rest.split_once('|') {
                (v, tail)
            } else {
                (rest, "")
            };
            values.insert(key.to_string(), value.to_string());
            s = next;
        }
        if values.is_empty() {
            None
        } else {
            Some(Profile {
                name: name.to_string(),
                values,
            })
        }
    }

    /// One setting as it is written.
    pub fn text(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    /// One setting as a number.
    pub fn number(&self, key: &str) -> Option<f32> {
        self.text(key)?.trim().parse().ok()
    }

    /// One setting as true or false.
    pub fn flag(&self, key: &str) -> Option<bool> {
        match self.text(key)?.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        }
    }

    /// One setting as a colour, written `#r,g,b,a` or `#r,g,b`. When a setting
    /// stores a two-colour gradient `#near|#far` (as `static_fog_colors` does),
    /// this returns the first colour; use [`Self::last_colour`] for the far
    /// colour.
    pub fn colour(&self, key: &str) -> Option<[f32; 3]> {
        let raw = self.text(key)?.split('|').next()?;
        parse_colour(raw)
    }

    /// The last colour in a single or pipe-separated gradient (`#near|#far`).
    pub fn last_colour(&self, key: &str) -> Option<[f32; 3]> {
        let raw = self.text(key)?.rsplit('|').next()?;
        parse_colour(raw)
    }

    /// One setting as an RGBA colour `#r,g,b,a` (defaulting alpha to `1.0`).
    pub fn colour4(&self, key: &str) -> Option<[f32; 4]> {
        let raw = self.text(key)?.split('|').next()?;
        parse_colour4(raw)
    }
}

fn parse_colour(raw: &str) -> Option<[f32; 3]> {
    let [r, g, b, _] = parse_colour4(raw)?;
    Some([r, g, b])
}

fn parse_colour4(raw: &str) -> Option<[f32; 4]> {
    let body = raw.trim().strip_prefix('#')?;
    let mut parts = body.split(',');
    let mut channel = || parts.next()?.trim().parse::<f32>().ok();
    Some([channel()?, channel()?, channel()?, channel().unwrap_or(1.0)])
}

/// Every room profile an `area.dat` holds, in file order.
pub fn profiles_of(bytes: &[u8]) -> Result<Vec<Profile>, String> {
    let section = area::section(bytes, 3).map_err(|error| error.to_string())?;
    let mut out = Vec::new();
    let mut name: Option<&str> = None;
    for text in &area::texts(section) {
        if text.starts_with('~') {
            if let Some(name) = name.take()
                && let Some(profile) = Profile::read(name, text)
            {
                out.push(profile);
            }
        } else {
            name = Some(text);
        }
    }
    Ok(out)
}

/// The profile a room's own name asks for, ignoring case.
pub fn named<'a>(profiles: &'a [Profile], name: &str) -> Option<&'a Profile> {
    profiles
        .iter()
        .find(|profile| profile.name.eq_ignore_ascii_case(name.trim()))
}

/// Which profile each room is lit by, one entry per room, in order.
///
/// A room named exactly like a profile takes it. A room with no profile of its
/// own takes the profile no other room claimed that its name shares the
/// longest start with, which is how the Jedi Knight's ship lights its eleven
/// interior rooms: the cockpit and the exterior have profiles of their own,
/// and every other room takes `spc_ps_jedi_int_blue`, the area's remaining
/// interior profile, because `spc_ps_jedi_int_` is what their names share with
/// it. A room that shares nothing with any unclaimed profile answers `None`
/// and leaves the choice to the caller.
///
/// [verify] that SWTOR resolves a room's lighting this way. The area's settings
/// text names profiles, but no room in the ship's file points at one, so the
/// exact-then-nearest rule is inferred from the names. Without it the ship's
/// eleven interior rooms had no light of their own and fell back to the area's
/// exterior profile, which is outdoors and ungraded.
pub fn rooms_to_profiles(profiles: &[Profile], rooms: &[String]) -> Vec<Option<usize>> {
    rooms_to_profiles_with_schemes(profiles, rooms, &[])
}

/// Resolves each room to its lighting profile in `profiles`.
///
/// A room whose `<room>.dat` section 2 explicitly names a scheme takes that
/// profile directly (case-insensitively). Any remaining room falls back to an
/// exact room-name match, and then to the unclaimed profile sharing the
/// longest prefix of at least 8 characters.
pub fn rooms_to_profiles_with_schemes(
    profiles: &[Profile],
    rooms: &[String],
    schemes: &[Option<String>],
) -> Vec<Option<usize>> {
    let mut taken = vec![false; profiles.len()];
    let mut out = vec![None; rooms.len()];
    for (index, room) in rooms.iter().enumerate() {
        if let Some(scheme) = schemes.get(index).and_then(|s| s.as_deref())
            && let Some(profile) = profiles
                .iter()
                .position(|profile| profile.name.eq_ignore_ascii_case(scheme.trim()))
        {
            out[index] = Some(profile);
            continue;
        }
        if let Some(profile) = profiles
            .iter()
            .position(|profile| profile.name.eq_ignore_ascii_case(room.trim()))
        {
            taken[profile] = true;
            out[index] = Some(profile);
        }
    }
    for (index, room) in rooms.iter().enumerate() {
        if out[index].is_some() {
            continue;
        }
        let room = room.to_ascii_lowercase();
        let mut best: Option<(usize, usize)> = None;
        for (slot, profile) in profiles.iter().enumerate() {
            if taken[slot] {
                continue;
            }
            let shared = room
                .chars()
                .zip(profile.name.to_ascii_lowercase().chars())
                .take_while(|(a, b)| a == b)
                .count();
            // A shared start has to mean something: one letter in common says
            // nothing about which light a room is under.
            if shared < 8 {
                continue;
            }
            if best.is_none_or(|(shortest, _)| shared > shortest) {
                best = Some((shared, slot));
            }
        }
        out[index] = best.map(|(_, slot)| slot);
    }
    out
}

/// The static light model of a room lit by an ambient and a diffuse colour.
const AMBIENT_DIFFUSE: &str = "ambient_diffuse";

/// What one room's profile says lights it.
#[derive(Debug, Clone, PartialEq)]
pub struct Lighting {
    pub profile: String,
    /// `three_point` or `ambient_diffuse` for a room lit by the colours below,
    /// `textured` for one shaded by its baked illumination ramp.
    pub model: String,
    pub front: [f32; 3],
    pub side: [f32; 3],
    pub back: [f32; 3],
    /// `static_light_intensity`, the scale on all three colours.
    pub intensity: f32,
    /// `rimlight_intensity`, the scale on the colour behind the subject.
    pub rim: f32,
    /// Degrees, measured from +x towards +y.
    pub azimuth: f32,
    /// Degrees, measured from straight up. Past 90 the light stands below the
    /// horizon, which is how an interior says it has no sun.
    pub polar: f32,
    pub shadows: bool,
    pub outdoor: bool,
    /// The baked ramp a `textured` room is shaded by, as the profile names
    /// it.
    pub illumination_map: Option<String>,
    /// The cubemap the room reflects, as the profile names it.
    pub environment_map: Option<String>,
    /// The 3D colour grading LUT the room names, when present.
    pub color_lookup_table: Option<String>,
    /// The room holding this profile's skybox / space scene, when named.
    pub skyscene_room: Option<String>,
    /// Distance fog settings from the room profile.
    pub fog_start: f32,
    pub fog_ramp: f32,
    pub fog_min: f32,
    pub fog_max: f32,
    pub fog_colour: [f32; 3],
    pub fog_colour_near: [f32; 3],
    pub fog_colour_far: [f32; 3],
    pub fog_colour_sky: [f32; 3],
    /// The alpha of `static_fog_color_sky`. The fog amount is multiplied by it
    /// towards the sky, so 1 changes nothing.
    pub fog_sky_boost: f32,
    pub fog_colors_start: f32,
    pub fog_colors_end: f32,
    pub is_two_color_fog: bool,
    /// The bloom's strength, the strength of glowing parts, and the strength
    /// and cut-off of highlights (`specular_bloom_cutoff`).
    pub bloom_intensity: f32,
    pub emissive_bloom: f32,
    pub specular_bloom: f32,
    pub bloom_cutoff: f32,
    /// `skybox_bloom_cutoff` and `skybox_bloom_intensity`: how bright the sky
    /// must be before it blooms, and how strongly it then blooms. The game's
    /// defaults are 0.5 and 1.
    pub sky_bloom_cutoff: f32,
    pub sky_bloom_intensity: f32,
    /// Sky specular intensity and view clip distance from the room profile.
    pub skyspec_intensity: f32,
    pub clip_distance: f32,
    /// Scrolling cloud / projected gobo light texture settings, when enabled.
    pub scrolling: ScrollingLight,
}

/// Scrolling cloud-shadow or projected gobo light settings from `area.dat`.
#[derive(Debug, Clone, PartialEq)]
pub struct ScrollingLight {
    pub enabled: bool,
    pub texture_map: Option<String>,
    pub tile_rate: f32,
    pub u_speed: f32,
    pub v_speed: f32,
    pub mask_map: Option<String>,
    pub mask_tile_rate: f32,
    pub mask_u_speed: f32,
    pub mask_v_speed: f32,
    pub final_brightness: f32,
    pub final_contrast: f32,
    /// Length in seconds of one swing of the texture's back-and-forth
    /// scroll. Zero or less turns the swing off.
    pub ping_pong_time: f32,
    /// Extra U and V speed of the texture's swing.
    pub ping_pong_speed: [f32; 2],
    /// Length in seconds of one swing of the mask's back-and-forth scroll.
    pub mask_ping_pong_time: f32,
    /// Extra U and V speed of the mask's swing.
    pub mask_ping_pong_speed: [f32; 2],
}

/// The game's own values for a scheme that leaves a scrolling-light
/// setting out.
impl Default for ScrollingLight {
    fn default() -> Self {
        Self {
            enabled: false,
            texture_map: None,
            tile_rate: 7.0,
            u_speed: 0.5,
            v_speed: 0.0,
            mask_map: None,
            mask_tile_rate: 5.0,
            mask_u_speed: 0.1,
            mask_v_speed: -0.2,
            final_brightness: 0.0,
            final_contrast: 1.0,
            ping_pong_time: 0.0,
            ping_pong_speed: [0.0; 2],
            mask_ping_pong_time: 0.0,
            mask_ping_pong_speed: [0.0; 2],
        }
    }
}

/// The running scroll of one scheme's cloud texture and mask.
///
/// The offsets are in game units (10 metres) and are added to the world
/// position before it is divided by the tile rate. The game starts a scheme's
/// scroll from the clock time when the scheme becomes active, then adds each
/// frame's speed times the frame time. An offset that passes 16 tiles in
/// either direction jumps back by 32 tiles, which is a whole number of
/// texture repeats and so cannot be seen.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CloudScroll {
    /// Texture U, texture V, mask U and mask V offsets, in game units.
    pub offset: [f32; 4],
    /// The speeds of the last step, in game units a second.
    pub speed: [f32; 4],
    /// The offsets in full. Steps of one frame are so small that an `f32`
    /// would round each of them, and the clouds would drift.
    exact: [f64; 4],
    texture_phase: f64,
    texture_sign: f64,
    mask_phase: f64,
    mask_sign: f64,
    started: bool,
}

impl CloudScroll {
    /// Moves the scroll forward. `now` is the clock time in seconds and `dt`
    /// is the frame time in seconds. The first call starts the scroll from
    /// `now`; later calls step it by `dt`.
    pub fn advance(&mut self, s: &ScrollingLight, now: f64, dt: f64) {
        let tex_t = f64::from(s.ping_pong_time);
        let mask_t = f64::from(s.mask_ping_pong_time);
        let step = if self.started {
            // The game steps the mask's swing by dt / T squared, not dt / T.
            // This is copied as it is, so the mask swings slower than its
            // authored time says.
            if tex_t > 0.0 {
                self.texture_phase += dt / tex_t;
            }
            if mask_t > 0.0 {
                self.mask_phase += dt / (mask_t * mask_t);
            }
            dt
        } else {
            *self = CloudScroll {
                started: true,
                texture_sign: 1.0,
                mask_sign: 1.0,
                ..CloudScroll::default()
            };
            // The texture's starting phase is the time left over in the
            // swing, in seconds, and is not divided by the swing length.
            // The mask's starting phase is divided. Both are the game's own.
            if tex_t > 0.0 {
                self.texture_phase = now % tex_t;
            }
            if mask_t > 0.0 {
                self.mask_phase = (now % mask_t) / mask_t;
            }
            now
        };
        if tex_t <= 0.0 {
            self.texture_phase = 0.0;
            self.texture_sign = 1.0;
        } else if self.texture_phase > 1.0 {
            self.texture_phase -= 2.0;
            self.texture_sign = -self.texture_sign;
        }
        if mask_t <= 0.0 {
            self.mask_phase = 0.0;
            self.mask_sign = 1.0;
        } else if self.mask_phase > 1.0 {
            self.mask_phase -= 2.0;
            self.mask_sign = -self.mask_sign;
        }
        let swing = |t: f64, speed: f32, sign: f64, phase: f64| {
            if t > 0.0 {
                f64::from(speed) * sign * (1.0 - phase * phase)
            } else {
                0.0
            }
        };
        let speeds = [
            f64::from(s.u_speed)
                + swing(
                    tex_t,
                    s.ping_pong_speed[0],
                    self.texture_sign,
                    self.texture_phase,
                ),
            f64::from(s.v_speed)
                + swing(
                    tex_t,
                    s.ping_pong_speed[1],
                    self.texture_sign,
                    self.texture_phase,
                ),
            f64::from(s.mask_u_speed)
                + swing(
                    mask_t,
                    s.mask_ping_pong_speed[0],
                    self.mask_sign,
                    self.mask_phase,
                ),
            f64::from(s.mask_v_speed)
                + swing(
                    mask_t,
                    s.mask_ping_pong_speed[1],
                    self.mask_sign,
                    self.mask_phase,
                ),
        ];
        let tiles = [s.tile_rate, s.tile_rate, s.mask_tile_rate, s.mask_tile_rate];
        for i in 0..4 {
            let mut o = self.exact[i] + speeds[i] * step;
            let half = 16.0 * f64::from(tiles[i]);
            if o > half {
                o -= 2.0 * half;
            } else if o < -half {
                o += 2.0 * half;
            }
            self.exact[i] = o;
            self.offset[i] = o as f32;
            self.speed[i] = speeds[i] as f32;
        }
    }
}

impl Lighting {
    /// A profile's lighting, with the game's own defaults where it is
    /// silent: a white front light, a half-white side, no back light and a
    /// strength of one.
    pub fn of(profile: &Profile) -> Lighting {
        let model = profile.text("static_light_model").unwrap_or("textured");
        let [front, side, back] = if model.eq_ignore_ascii_case(AMBIENT_DIFFUSE) {
            // The game lights such a room as it lights a `three_point` one.
            // The ambient colour is the side and the back light, and the
            // diffuse colour is added to it for the front light.
            let ambient = profile.colour("static_light_ambient").unwrap_or([1.0; 3]);
            let diffuse = profile.colour("static_light_diffuse").unwrap_or([1.0; 3]);
            let front = std::array::from_fn(|i| ambient[i] + diffuse[i]);
            [front, ambient, ambient]
        } else {
            [
                profile.colour("static_light_front").unwrap_or([1.0; 3]),
                profile.colour("static_light_side").unwrap_or([0.5; 3]),
                profile.colour("static_light_back").unwrap_or([0.0; 3]),
            ]
        };
        Lighting {
            profile: profile.name.clone(),
            model: model.to_string(),
            front,
            side,
            back,
            intensity: profile.number("static_light_intensity").unwrap_or(1.0),
            // The game's own default when a scheme leaves it out is 2.
            rim: profile.number("rimlight_intensity").unwrap_or(2.0),
            azimuth: profile.number("light_azimuth").unwrap_or(0.0),
            polar: profile.number("light_polar").unwrap_or(90.0),
            shadows: profile.flag("cast_directional_shadows").unwrap_or(false),
            outdoor: profile.flag("is_outdoor").unwrap_or(false),
            illumination_map: non_empty(profile.text("illumination_map")),
            environment_map: non_empty(profile.text("environment_map")),
            color_lookup_table: non_empty(profile.text("color_lookup_table")),
            skyscene_room: non_empty(profile.text("skyscene_room")),
            fog_start: profile.number("static_fog_start").unwrap_or(10.0),
            fog_ramp: profile.number("static_fog_ramp").unwrap_or(30.0),
            fog_min: profile.number("static_fog_min").unwrap_or(0.0),
            fog_max: profile.number("static_fog_max").unwrap_or(0.0),
            // Outdoor areas store a near|far fog gradient in `static_fog_colors`
            // and a sky-matched horizon fog in `static_fog_color_sky`. Outdoors
            // use the far/sky colour for distant horizon haze; indoors blend
            // mostly toward the near stop so bright far stops (such as Carrick
            // Station's quarter fog) do not wash out mid-distance interiors.
            fog_colour: if profile.flag("is_outdoor").unwrap_or(false) {
                profile
                    .last_colour("static_fog_colors")
                    .or_else(|| profile.colour("static_fog_color_sky"))
                    .unwrap_or([0.55, 0.78, 0.95])
            } else {
                match (
                    profile.colour("static_fog_colors"),
                    profile.last_colour("static_fog_colors"),
                ) {
                    (Some(near), Some(far)) => [
                        near[0] * 0.75 + far[0] * 0.25,
                        near[1] * 0.75 + far[1] * 0.25,
                        near[2] * 0.75 + far[2] * 0.25,
                    ],
                    (Some(c), None) | (None, Some(c)) => c,
                    (None, None) => [1.0; 3],
                }
            },
            fog_colour_near: profile
                .colour("static_fog_colors")
                .or_else(|| profile.colour("static_fog_color_sky"))
                .unwrap_or([0.55, 0.78, 0.95]),
            fog_colour_far: profile
                .last_colour("static_fog_colors")
                .or_else(|| profile.colour("static_fog_colors"))
                .or_else(|| profile.colour("static_fog_color_sky"))
                .unwrap_or([0.55, 0.78, 0.95]),
            fog_colour_sky: profile
                .colour4("static_fog_color_sky")
                .map(|c| [c[0], c[1], c[2]])
                .or_else(|| profile.last_colour("static_fog_colors"))
                .unwrap_or([0.65, 0.85, 0.98]),
            fog_sky_boost: profile
                .colour4("static_fog_color_sky")
                .map_or(1.0, |c| c[3]),
            fog_colors_start: profile.number("static_fog_colors_start").unwrap_or(5.0),
            fog_colors_end: profile.number("static_fog_colors_end").unwrap_or(20.0),
            is_two_color_fog: profile
                .text("static_fog_colors")
                .is_some_and(|s| s.contains('|'))
                || profile.flag("is_outdoor").unwrap_or(false),
            bloom_intensity: profile.number("bloom_intensity").unwrap_or(1.0),
            emissive_bloom: profile.number("emissive_bloom_intensity").unwrap_or(1.0),
            specular_bloom: profile.number("specular_bloom_intensity").unwrap_or(1.0),
            bloom_cutoff: profile.number("specular_bloom_cutoff").unwrap_or(0.75),
            sky_bloom_cutoff: profile.number("skybox_bloom_cutoff").unwrap_or(0.5),
            sky_bloom_intensity: profile.number("skybox_bloom_intensity").unwrap_or(1.0),
            skyspec_intensity: profile.number("skyspec_intensity").unwrap_or(1.0),
            clip_distance: profile.number("static_clip_distance").unwrap_or(100.0),
            scrolling: ScrollingLight {
                enabled: profile
                    .flag("enable_scrolling_light_textures")
                    .unwrap_or(false),
                texture_map: non_empty(profile.text("texture_scrolling_map")),
                tile_rate: profile.number("texture_tile_rate").unwrap_or(7.0),
                u_speed: profile.number("texture_u_scroll_speed").unwrap_or(0.5),
                v_speed: profile.number("texture_v_scroll_speed").unwrap_or(0.0),
                mask_map: non_empty(profile.text("mask_scrolling_map")),
                mask_tile_rate: profile.number("mask_tile_rate").unwrap_or(5.0),
                mask_u_speed: profile.number("mask_u_scroll_speed").unwrap_or(0.1),
                mask_v_speed: profile.number("mask_v_scroll_speed").unwrap_or(-0.2),
                final_brightness: profile.number("final_brightness").unwrap_or(0.0),
                final_contrast: profile.number("final_contrast").unwrap_or(1.0),
                ping_pong_time: profile.number("texture_ping_pong_time").unwrap_or(0.0),
                ping_pong_speed: [
                    profile.number("texture_ping_pong_u_speed").unwrap_or(0.0),
                    profile.number("texture_ping_pong_v_speed").unwrap_or(0.0),
                ],
                mask_ping_pong_time: profile.number("mask_ping_pong_time").unwrap_or(0.0),
                mask_ping_pong_speed: [
                    profile.number("mask_ping_pong_u_speed").unwrap_or(0.0),
                    profile.number("mask_ping_pong_v_speed").unwrap_or(0.0),
                ],
            },
        }
    }

    /// Whether the room is lit by the three colours rather than by its baked
    /// ramp.
    pub fn three_point(&self) -> bool {
        self.model.eq_ignore_ascii_case("three_point")
    }

    /// Whether the game shades the room with the ramp its `illumination_map`
    /// names. For the `three_point` and `ambient_diffuse` models it makes a
    /// ramp from the room's colours instead, even when the profile still
    /// names a file.
    pub fn takes_ramp(&self) -> bool {
        !self.three_point() && !self.model.eq_ignore_ascii_case(AMBIENT_DIFFUSE)
    }

    /// Whether this is the area's own scheme. A room that names no scheme, or
    /// one the area does not hold, is lit by it too.
    pub fn is_area_scheme(&self) -> bool {
        self.profile.eq_ignore_ascii_case("area")
    }

    /// The direction towards the key light, in the game's axes (x right, y
    /// forward, z up), from the polar angle off straight up and the azimuth
    /// off +x.
    pub fn toward(&self) -> [f32; 3] {
        let polar = self.polar.to_radians();
        let azimuth = self.azimuth.to_radians();
        [
            polar.sin() * azimuth.cos(),
            polar.sin() * azimuth.sin(),
            polar.cos(),
        ]
    }
}

/// The asset a light instance places. Every lamp in the ship points at this
/// one file; the instance's own properties say what the light is.
pub const LIGHT_ASSET: &str = "\\engine\\light.lit";

/// Placed `.lit` light type enum (`0x36a29a30`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum LightType {
    #[default]
    Undefined = 0,
    Directional = 1,
    Omni = 2,
    Spot = 3,
    Projected = 4,
    Unknown = 5,
    EndValue = 6,
}

impl LightType {
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Directional,
            2 => Self::Omni,
            3 => Self::Spot,
            4 => Self::Projected,
            5 => Self::Unknown,
            6 => Self::EndValue,
            _ => Self::Undefined,
        }
    }

    pub fn from_str_name(s: &str) -> Self {
        match s.trim().to_ascii_uppercase().as_str() {
            "DIRECTIONAL" | "1" => Self::Directional,
            "OMNI" | "2" => Self::Omni,
            "SPOT" | "3" => Self::Spot,
            "PROJECTED" | "4" => Self::Projected,
            "UNKNOWN" | "5" => Self::Unknown,
            "END_VALUE" | "6" => Self::EndValue,
            _ => Self::Undefined,
        }
    }
}

/// The property ids a `.lit` instance carries (all 24 primary properties plus
/// three auxiliary hashes).
pub const LAMP_LIGHT_TYPE: u32 = 0x36a2_9a30;
pub const LAMP_COLOUR: u32 = 0xa67a_e663;
pub const LAMP_RANGE: u32 = 0x16e9_29fd;
pub const LAMP_INTENSITY: u32 = 0xbc68_cff3;
pub const LAMP_INNER_ANGLE: u32 = 0xcf95_209d;
pub const LAMP_OUTER_ANGLE: u32 = 0x8fbc_0a98;
pub const LAMP_PROFILE: u32 = 0x429c_878a;
pub const LAMP_FALLOFF: u32 = 0x3b92_d7b4;
pub const LAMP_LENS: u32 = 0x6c84_a1cd;
pub const LAMP_RESTRICT_TO_ROOM: u32 = 0x279a_7732;
pub const LAMP_REFLECT: u32 = 0x01cd_b4fd;
pub const LAMP_DO_BUMP: u32 = 0x2679_4861;
pub const LAMP_DO_SPECULAR: u32 = 0x3ee0_998e;
pub const LAMP_DO_HEIGHTMAPS: u32 = 0xc5b2_9609;
pub const LAMP_DO_GRANNY: u32 = 0x9252_24ae;
pub const LAMP_DO_CHARACTERS: u32 = 0x0d59_b255;
pub const LAMP_DO_SPEED_TREE: u32 = 0x3902_c81a;
pub const LAMP_DO_WATER: u32 = 0xb37c_b64c;
pub const LAMP_CASTS_SHADOWS: u32 = 0xdbcf_d77f;
pub const LAMP_SHADOW_ANGLE: u32 = 0xea6e_4f13;
pub const LAMP_SHADOW_DEAD_ZONE: u32 = 0x1be9_d670;
pub const LAMP_SHADOW_DEPTH_BIAS_MODIFIER: u32 = 0x00e2_72d3;
pub const LAMP_CUBE_SHADOWS: u32 = 0x373e_229e;
pub const LAMP_SOURCE_OFFSET: u32 = 0x6cb2_80ce;
/// Auxiliary `.lit` property hashes.
pub const LAMP_AUX_IGNORED_FLOAT: u32 = 0xb437_5ba7;
pub const LAMP_AUX_ENUM_3BIT: u32 = 0x71a3_1565;
pub const LAMP_AUX_SECONDARY_COLOUR: u32 = 0x94ee_4662;

/// The asset a placed area FX node uses (`\engine\fxplaceable.fxp`) and its
/// `.fxspec` name property (`0xc2676f38`).
pub const FX_PLACEABLE_ASSET: &str = "\\engine\\fxplaceable.fxp";
pub const FX_PLACEABLE_SPEC: u32 = 0xc267_6f38;

/// The asset a room-to-room visibility and lighting portal places, and its
/// target room property (`"<room_id> <room_name>"`).
pub const PORTAL_ASSET: &str = "\\engine\\portal.p";
pub const PORTAL_TARGET: u32 = 0xb041_39fd;

/// One light placed in a room, as its instance names it.
#[derive(Debug, Clone, PartialEq)]
pub struct Lamp {
    pub room: String,
    /// Metres, in the game's axes (x right, y forward, z up): the same scale
    /// the placed models use.
    pub position: [f32; 3],
    /// Reach of the light volume in metres (the largest per-axis half-extent).
    pub range: f32,
    /// Per-axis half-extents `(x, y, z)` of the light volume in metres
    /// (`|scale[axis]| * range * 10.0`).
    pub half_extents: [f32; 3],
    /// The instance's own colour, or white when it names none.
    pub colour: [f32; 3],
    /// The lamp's strength, a plain multiplier written as text.
    pub intensity: f32,
    /// The light ramp the lamp shines with, as `art/lights/...`.
    pub profile: Option<String>,
    /// The curve its light falls off along, as `art/lights/...`.
    pub falloff: Option<String>,
    /// The lens art its glow is drawn with, when it names one.
    pub lens: Option<String>,
    /// The fixture's own turn, as the instance stores it: degrees, read as
    /// (pitch, yaw, roll) the way placed models are (`spawners::placement_turn`).
    /// A lamp's light leaves it along its own local +Z: on the Jedi ship that
    /// direction points down for 92% of its 121 lamps. [verify] that the turn
    /// means the same thing on other areas.
    pub rotation: [f32; 3],
    /// Authored light type (`0x36a29a30`).
    pub light_type: LightType,
    /// Authored inner cone half-angle in radians (`0xcf95209d`), when present.
    pub inner_angle: Option<f32>,
    /// Authored outer cone half-angle in radians (`0x8fbc0a98`), when present.
    pub outer_angle: Option<f32>,
    /// The half angle in radians that a lamp's shadow map has along an axis on
    /// which its box is as wide as it is deep. It is the authored angle
    /// (`0xea6e4f13`) with the lamp's `Range` worked in ([`lamp_shadow_angle`]).
    pub shadow_angle: Option<f32>,
    /// How far in metres from the lamp its shadow map starts (`0x1be9d670`).
    /// It is at least 0.1 m.
    pub shadow_dead_zone: f32,
    /// Shadow depth-bias modifier (`0x00e272d3`).
    pub shadow_depth_bias_modifier: f32,
    /// The lamp's `Range` as stored, which [`Self::half_extents`] already
    /// holds. It is 1 for a lamp that names none.
    pub range_factor: f32,
    /// Light source offset (`0x6cb280ce`).
    pub source_offset: f32,
    /// Whether the light casts shadows (`0xdbcfd77f`).
    pub casts_shadows: bool,
    /// Whether the light is restricted to its owning room (`0x279a7732`).
    pub restrict_to_room: bool,
    /// Whether the light contributes to reflections (`0x01cdb4fd`).
    pub reflect: bool,
    pub do_bump: bool,
    pub do_specular: bool,
    pub do_heightmaps: bool,
    pub do_granny: bool,
    pub do_characters: bool,
    pub do_speed_tree: bool,
    pub do_water: bool,
    /// Auxiliary 3-bit enum (`0x71a31565`, masked to `0..=7`).
    pub aux_enum_3bit: u8,
    /// Optional secondary colour alias (`0x94ee4662`).
    pub secondary_colour: Option<[f32; 3]>,
}

/// Default reach of a lamp in metres when its instance carries no scale.
pub const DEFAULT_LAMP_RANGE: f32 = 12.0;

impl Lamp {
    /// Moves a lamp placed relative to a parent instance (a fixture on a
    /// lamp post model, say) into the area: its stored position and turn are
    /// in the parent's frame. Its range keeps its own scale.
    pub fn follow_parent(
        &mut self,
        objects: &std::collections::HashMap<u64, &area::Instance>,
        instance: &area::Instance,
    ) {
        if !instance.parent().is_some_and(|p| p != 0) {
            return;
        }
        let (at, turn, _) = crate::spawners::world_placement(objects, instance);
        self.position = at.to_array().map(|v| v * GR2_TO_METRES);
        self.rotation = crate::spawners::turn_degrees(turn);
    }

    /// The lamp one instance places, or `None` when the instance does not
    /// place a light at all.
    pub fn of(room: &str, asset: &str, instance: &area::Instance) -> Option<Lamp> {
        if !asset.to_ascii_lowercase().ends_with(".lit") {
            return None;
        }
        let position = instance.position()?.map(|value| value * GR2_TO_METRES);
        let range_he = lamp_range(instance);
        let scale = instance
            .scale()
            .filter(|s| s.iter().all(|v| v.is_finite()) && s.iter().any(|v| v.abs() > 0.001));
        let (half_extents, range) = lamp_reach(scale, range_he);
        let light_type = match prop(instance, LAMP_LIGHT_TYPE) {
            Some(area::Prop::Str(text)) => LightType::from_str_name(text),
            Some(area::Prop::Int(v)) => LightType::from_u32(*v as u32),
            Some(area::Prop::Group(v)) => LightType::from_u32(*v),
            Some(area::Prop::Long(v)) => LightType::from_u32(*v as u32),
            Some(area::Prop::Word(bytes)) => LightType::from_u32(u32::from_le_bytes(*bytes)),
            _ => LightType::Undefined,
        };
        let secondary_colour = colour_prop(instance, LAMP_AUX_SECONDARY_COLOUR);
        let colour = colour_prop(instance, LAMP_COLOUR)
            .or(secondary_colour)
            .unwrap_or([1.0; 3]);
        // Auxiliary hash `0xb4375ba7` is an ignored float property; `CubeShadows` is disabled.
        let _ = prop(instance, LAMP_AUX_IGNORED_FLOAT);
        let _ = prop(instance, LAMP_CUBE_SHADOWS);
        Some(Lamp {
            room: room.to_string(),
            position,
            range,
            half_extents,
            colour,
            intensity: f32_prop(instance, LAMP_INTENSITY).unwrap_or(1.0),
            profile: text_prop(instance, LAMP_PROFILE),
            falloff: text_prop(instance, LAMP_FALLOFF),
            lens: text_prop(instance, LAMP_LENS),
            rotation: instance.rotation().unwrap_or([0.0; 3]),
            light_type,
            inner_angle: f32_prop(instance, LAMP_INNER_ANGLE)
                .filter(|v| v.is_finite() && *v > 0.0 && *v <= std::f32::consts::FRAC_PI_2),
            outer_angle: f32_prop(instance, LAMP_OUTER_ANGLE)
                .filter(|v| v.is_finite() && *v > 0.0 && *v <= std::f32::consts::FRAC_PI_2),
            shadow_angle: f32_prop(instance, LAMP_SHADOW_ANGLE)
                .filter(|v| v.is_finite())
                .map(|v| lamp_shadow_angle(v, range_he)),
            shadow_dead_zone: f32_prop(instance, LAMP_SHADOW_DEAD_ZONE)
                .filter(|v| v.is_finite())
                .unwrap_or(0.0)
                .max(0.01)
                * GR2_TO_METRES,
            range_factor: range_he.unwrap_or(1.0),
            shadow_depth_bias_modifier: f32_prop(instance, LAMP_SHADOW_DEPTH_BIAS_MODIFIER)
                .filter(|v| v.is_finite())
                .unwrap_or(0.0),
            source_offset: f32_prop(instance, LAMP_SOURCE_OFFSET)
                .filter(|v| v.is_finite())
                .unwrap_or(0.0),
            casts_shadows: bool_prop(instance, LAMP_CASTS_SHADOWS).unwrap_or(false),
            restrict_to_room: bool_prop(instance, LAMP_RESTRICT_TO_ROOM).unwrap_or(false),
            reflect: bool_prop(instance, LAMP_REFLECT).unwrap_or(false),
            do_bump: bool_prop(instance, LAMP_DO_BUMP).unwrap_or(true),
            do_specular: bool_prop(instance, LAMP_DO_SPECULAR).unwrap_or(true),
            do_heightmaps: bool_prop(instance, LAMP_DO_HEIGHTMAPS).unwrap_or(true),
            do_granny: bool_prop(instance, LAMP_DO_GRANNY).unwrap_or(true),
            do_characters: bool_prop(instance, LAMP_DO_CHARACTERS).unwrap_or(true),
            do_speed_tree: bool_prop(instance, LAMP_DO_SPEED_TREE).unwrap_or(true),
            do_water: bool_prop(instance, LAMP_DO_WATER).unwrap_or(true),
            aux_enum_3bit: match prop(instance, LAMP_AUX_ENUM_3BIT) {
                Some(area::Prop::Int(v)) => (*v as u8) & 7,
                Some(area::Prop::Long(v)) => (*v as u8) & 7,
                Some(area::Prop::Word(bytes)) => (u32::from_le_bytes(*bytes) as u8) & 7,
                _ => 0,
            },
            secondary_colour,
        })
    }
}

/// A lamp's light volume: its half-extents along its own three axes and the
/// largest of them, in metres. Each half-extent is the instance's scale on
/// that axis times its `Range`, in game units (1 unit is 10 metres). A lamp
/// with no scale uses its range on every axis. A lamp with neither reaches
/// [`DEFAULT_LAMP_RANGE`].
fn lamp_reach(scale: Option<[f32; 3]>, range: Option<f32>) -> ([f32; 3], f32) {
    let half_extents = match (scale, range) {
        (Some(s), Some(r)) => s.map(|v| (v.abs() * r * GR2_TO_METRES).clamp(0.1, 200.0)),
        (Some(s), None) => s.map(|v| (v.abs() * GR2_TO_METRES).clamp(0.1, 200.0)),
        (None, Some(r)) => [(r * GR2_TO_METRES).clamp(0.1, 200.0); 3],
        (None, None) => [DEFAULT_LAMP_RANGE; 3],
    };
    let range = half_extents[0]
        .max(half_extents[1])
        .max(half_extents[2])
        .clamp(0.1, 200.0);
    (half_extents, range)
}

/// The half angle of a lamp's shadow map, from its authored angle and its
/// `Range`, both as stored. An angle of 0 or less acts as 45 degrees, and one
/// over 90 degrees acts as 90 degrees. The game multiplies the angle's tangent
/// by the range, and a missing range acts as 1.
pub fn lamp_shadow_angle(authored: f32, range: Option<f32>) -> f32 {
    let half = if authored <= 0.0 {
        std::f32::consts::FRAC_PI_4
    } else {
        authored
    };
    if half >= std::f32::consts::FRAC_PI_2 {
        return std::f32::consts::FRAC_PI_2;
    }
    (half.tan() * range.unwrap_or(1.0)).atan()
}

/// One light property's value as a placeable record stores it. A record
/// keeps its lamp's settings in maps of text, numbers and switches, keyed by
/// the property's name.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LampValue<'a> {
    Text(&'a str),
    Float(f32),
    Int(i64),
    Bool(bool),
}

impl LampValue<'_> {
    fn float(self) -> Option<f32> {
        match self {
            Self::Float(v) => Some(v),
            Self::Int(v) => Some(v as f32),
            Self::Text(t) => t.trim().parse().ok(),
            Self::Bool(_) => None,
        }
    }

    fn flag(self) -> Option<bool> {
        match self {
            Self::Bool(v) => Some(v),
            Self::Int(v) => Some(v != 0),
            Self::Float(v) => Some(v != 0.0),
            Self::Text(t) => match t.trim().to_ascii_lowercase().as_str() {
                "true" | "1" => Some(true),
                "false" | "0" => Some(false),
                _ => None,
            },
        }
    }

    fn text(self) -> Option<String> {
        match self {
            Self::Text(t) if !t.trim().is_empty() => Some(t.trim().to_string()),
            _ => None,
        }
    }

    /// A colour written as `#r,g,b,a` text, each part from 0 to 1.
    fn colour(self) -> Option<[f32; 3]> {
        let Self::Text(t) = self else { return None };
        let parts: Vec<f32> = t
            .trim()
            .trim_start_matches('#')
            .split(',')
            .map(|p| p.trim().parse::<f32>())
            .collect::<Result<_, _>>()
            .ok()?;
        (parts.len() >= 3).then(|| [parts[0], parts[1], parts[2]])
    }
}

impl Lamp {
    /// The lamp a placeable record places. `position` is in metres in the
    /// area, `rotation` is the lamp's turn in degrees as a room instance
    /// stores it, and `scale` is the row's own scale. `named` gives each
    /// property by its name (`Color`, `Range`, `DoCharacters`). A property
    /// the record leaves out takes the same default a room lamp takes.
    pub fn of_named<'a>(
        room: &str,
        position: [f32; 3],
        rotation: [f32; 3],
        scale: Option<[f32; 3]>,
        named: &dyn Fn(&str) -> Option<LampValue<'a>>,
    ) -> Lamp {
        let float = |name: &str| named(name).and_then(LampValue::float);
        let flag =
            |name: &str, default: bool| named(name).and_then(LampValue::flag).unwrap_or(default);
        let range = float("Range").filter(|r| r.is_finite() && *r > 0.01);
        let scale =
            scale.filter(|s| s.iter().all(|v| v.is_finite()) && s.iter().any(|v| v.abs() > 0.001));
        let shadow_range = range;
        let (half_extents, range) = lamp_reach(scale, range);
        let light_type = match named("LightType") {
            Some(LampValue::Text(t)) => LightType::from_str_name(t),
            Some(LampValue::Int(v)) => LightType::from_u32(v as u32),
            _ => LightType::Undefined,
        };
        Lamp {
            room: room.to_string(),
            position,
            range,
            half_extents,
            colour: named("Color")
                .and_then(LampValue::colour)
                .unwrap_or([1.0; 3]),
            intensity: float("Intensity").unwrap_or(1.0),
            profile: named("RampMap").and_then(LampValue::text),
            falloff: named("Falloff").and_then(LampValue::text),
            lens: named("IlluminationMap").and_then(LampValue::text),
            rotation,
            light_type,
            // A placeable's lamp names no cone angles.
            inner_angle: None,
            outer_angle: None,
            shadow_angle: float("ShadowAngle")
                .filter(|v| v.is_finite())
                .map(|v| lamp_shadow_angle(v, shadow_range)),
            shadow_dead_zone: 0.01 * GR2_TO_METRES,
            shadow_depth_bias_modifier: 0.0,
            range_factor: shadow_range.unwrap_or(1.0),
            source_offset: float("SourceOffset")
                .filter(|v| v.is_finite())
                .unwrap_or(0.0),
            casts_shadows: flag("CastsShadows", false),
            restrict_to_room: flag("RestrictToRoom", false),
            reflect: false,
            do_bump: true,
            do_specular: true,
            do_heightmaps: flag("DoHeightmaps", true),
            do_granny: flag("DoGranny", true),
            do_characters: flag("DoCharacters", true),
            do_speed_tree: flag("DoSpeedTree", true),
            do_water: flag("DoWater", true),
            aux_enum_3bit: 0,
            secondary_colour: None,
        }
    }
}

pub(crate) fn prop(instance: &area::Instance, id: u32) -> Option<&area::Prop> {
    instance
        .props
        .iter()
        .find(|(key, _)| *key == id)
        .map(|(_, value)| value)
}

fn colour_prop(instance: &area::Instance, id: u32) -> Option<[f32; 3]> {
    match prop(instance, id) {
        Some(area::Prop::Vec4(colour)) => Some([colour[0], colour[1], colour[2]]),
        Some(area::Prop::Vec3(colour)) => Some(*colour),
        _ => None,
    }
}

/// The `Range` of a lamp. A room stores it twice: first as the number 0, and
/// then as text with the real value, so this reads the last value above 0.
fn lamp_range(instance: &area::Instance) -> Option<f32> {
    let stored = instance.props.iter().filter(|(key, _)| *key == LAMP_RANGE);
    stored
        .filter_map(|(_, value)| f32_of(value))
        .rfind(|r| r.is_finite() && *r > 0.01)
}

pub(crate) fn f32_prop(instance: &area::Instance, id: u32) -> Option<f32> {
    f32_of(prop(instance, id)?)
}

fn f32_of(value: &area::Prop) -> Option<f32> {
    match value {
        area::Prop::Word(bytes) => Some(f32::from_le_bytes(*bytes)),
        area::Prop::Str(text) => text.trim().parse::<f32>().ok(),
        area::Prop::Int(v) => Some(*v as f32),
        area::Prop::Long(v) => Some(*v as f32),
        _ => None,
    }
}

fn bool_prop(instance: &area::Instance, id: u32) -> Option<bool> {
    match prop(instance, id) {
        Some(area::Prop::Bool(v)) => Some(*v),
        Some(area::Prop::Int(v)) => Some(*v != 0),
        Some(area::Prop::Long(v)) => Some(*v != 0),
        Some(area::Prop::Word(bytes)) => Some(u32::from_le_bytes(*bytes) != 0),
        Some(area::Prop::Str(text)) => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn text_prop(instance: &area::Instance, id: u32) -> Option<String> {
    match prop(instance, id) {
        Some(area::Prop::Str(text)) if !text.trim().is_empty() => Some(text.trim().to_string()),
        _ => None,
    }
}

/// Every light an area's rooms place, in room order.
pub fn lamps(files: &dyn Files, area_id: &str) -> Result<Vec<Lamp>, String> {
    let base = crate::areas::area_folder(area_id);
    let bytes = files
        .read(&format!("{base}/area.dat"))
        .ok_or("area.dat is not in the install")??;
    let area = area::read_area(&bytes).map_err(|error| error.to_string())?;
    let assets = area.asset_map();
    let mut out = Vec::new();
    for room in &area.rooms {
        let Some(Ok(bytes)) = files.read(&format!("{base}/{room}.dat")) else {
            continue;
        };
        let Ok(instances) = area::read_room(&bytes) else {
            continue;
        };
        let objects: std::collections::HashMap<u64, &area::Instance> =
            instances.iter().map(|i| (i.id, i)).collect();
        for instance in &instances {
            let Some(&asset) = assets.get(&instance.asset) else {
                continue;
            };
            if let Some(mut lamp) = Lamp::of(room, asset, instance) {
                lamp.follow_parent(&objects, instance);
                out.push(lamp);
            }
        }
    }
    Ok(out)
}

/// Extracts all placed lamps from an already-parsed area.
pub fn lamps_from(parsed: &crate::areas::ParsedArea) -> Vec<Lamp> {
    let assets = parsed.area.asset_map();
    let objects: std::collections::HashMap<u64, &area::Instance> = parsed
        .rooms
        .iter()
        .filter_map(|(_, i)| i.as_ref().and_then(|r| r.as_ref().ok()))
        .flatten()
        .map(|i| (i.id, i))
        .collect();
    let mut out = Vec::new();
    for (room, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        for instance in instances {
            let Some(&asset) = assets.get(&instance.asset) else {
                continue;
            };
            if let Some(mut lamp) = Lamp::of(room, asset, instance) {
                lamp.follow_parent(&objects, instance);
                out.push(lamp);
            }
        }
    }
    out
}

/// The install path an art name points at, as a texture: `art\lights\x` and
/// `art/lights/x` both become `/resources/art/lights/x.dds`.
pub fn art_texture(name: &str) -> String {
    let trimmed = name
        .trim()
        .trim_start_matches(['/', '\\'])
        .replace('\\', "/");
    let trimmed = trimmed.strip_suffix(".dds").unwrap_or(&trimmed);
    format!("/resources/{trimmed}.dds")
}

/// The colours along a light ramp, from its darkest end to its brightest.
///
/// A ramp is a 32 by 2 texture in the game's art, named `art/lights/...`
/// with no extension. On the interior ramps checked both rows hold the same
/// gradient: the ship's runs from a dark blue to a lighter one, and
/// `fill_warm_space` from black to a warm grey. An outdoor ramp's rows
/// differ at the bright end: `tyt_exterior_lightramp` ends in a blue-grey
/// (`8396a9`) on its first row and a warm cream (`fcfcf1`) on its second,
/// read here as the shadowed and the sunlit row [verify against the game's
/// shader]. This returns the last row, the sunlit one.
pub fn ramp(files: &dyn Files, name: &str) -> Result<Vec<[f32; 3]>, String> {
    ramp_2d(files, name).map(|[_shadow, lit]| lit)
}

/// Reads both the shadowed (`v = 0.25`) and lit (`v = 0.75`) rows of a 2D
/// SWTOR `illumination_map` DDS ramp texture.
pub fn ramp_2d(files: &dyn Files, name: &str) -> Result<[Vec<[f32; 3]>; 2], String> {
    let path = art_texture(name);
    let bytes = files
        .read(&path)
        .ok_or_else(|| format!("{path}: not in the install"))??;
    let image = fmt_swtor::dds::read(&bytes)?;
    let width = image.width as usize;
    let height = image.height as usize;
    let pixels = image.rgba.as_chunks::<4>().0;
    let read_row = |row: usize| -> Vec<[f32; 3]> {
        let r = row.min(height.saturating_sub(1));
        pixels
            .iter()
            .skip(r * width)
            .take(width)
            .map(|pixel| {
                [
                    f32::from(pixel[0]) / 255.0,
                    f32::from(pixel[1]) / 255.0,
                    f32::from(pixel[2]) / 255.0,
                ]
            })
            .collect()
    };
    // The game's shaders read the shadowed colours at v = 0.25 and the lit
    // colours at v = 0.75, with linear filtering. On a two-row ramp those are
    // the two row centres; on a taller one they fall between rows.
    let read_at = |v: f32| -> Vec<[f32; 3]> {
        let last = height.saturating_sub(1) as f32;
        let pos = (v * height as f32 - 0.5).clamp(0.0, last);
        let lo = pos.floor() as usize;
        let t = pos - lo as f32;
        let a = read_row(lo);
        if t <= 0.0 {
            return a;
        }
        let b = read_row(lo + 1);
        a.iter()
            .zip(&b)
            .map(|(a, b)| {
                [
                    a[0] + (b[0] - a[0]) * t,
                    a[1] + (b[1] - a[1]) * t,
                    a[2] + (b[2] - a[2]) * t,
                ]
            })
            .collect()
    };
    Ok([read_at(0.25), read_at(0.75)])
}

/// Decodes a 2D lighting texture (scrolling cloud map, cloud mask, or
/// `lightIlluminationMap` gobo) into `(width, height, rgba8)` pixels.
pub fn light_texture_rgba(files: &dyn Files, name: &str) -> Result<(u32, u32, Vec<u8>), String> {
    let path = art_texture(name);
    let bytes = files
        .read(&path)
        .ok_or_else(|| format!("{path}: not in the install"))??;
    let image = fmt_swtor::dds::read(&bytes)?;
    Ok((image.width, image.height, image.rgba))
}

/// Decodes a 1D `lightFalloffMap` DDS texture along its middle row (`v = 0.5`)
/// into normalized RGB samples matching SWTOR's local-light falloff lookup.
pub fn falloff_1d(files: &dyn Files, name: &str) -> Result<Vec<[f32; 3]>, String> {
    let (w, h, rgba) = light_texture_rgba(files, name)?;
    let width = w as usize;
    let height = h as usize;
    if width == 0 || height == 0 {
        return Err(format!("{name}: empty falloff texture"));
    }
    let row = (height / 2).min(height - 1);
    let pixels = rgba.as_chunks::<4>().0;
    Ok(pixels
        .iter()
        .skip(row * width)
        .take(width)
        .map(|p| {
            [
                f32::from(p[0]) / 255.0,
                f32::from(p[1]) / 255.0,
                f32::from(p[2]) / 255.0,
            ]
        })
        .collect())
}

/// The six faces of the cubemap a room's `environment_map` names, packed as
/// one buffer in the order a cubemap is addressed (+x, -x, +y, -y, +z, -z),
/// with the size of one face. Each face holds its own smaller levels right
/// after its first one, as [`environment_levels`] counts them. The artists
/// blurred those levels for rough surfaces to reflect.
pub fn environment_faces(files: &dyn Files, name: &str) -> Result<(u32, Vec<u8>), String> {
    let path = art_texture(name);
    let bytes = files
        .read(&path)
        .ok_or_else(|| format!("{path}: not in the install"))??;
    if fmt_swtor::dds::faces(&bytes)? != 6 {
        return Err(format!("{path}: not a cubemap"));
    }
    let mut images = Vec::with_capacity(6);
    let mut size = 0;
    for face in 0..6 {
        let image = fmt_swtor::dds::read_face(&bytes, face)?;
        if image.width != image.height {
            return Err(format!("{path}: a face is not square"));
        }
        if size == 0 {
            size = image.width;
        } else if size != image.width {
            return Err(format!("{path}: its faces differ in size"));
        }
        images.push(image);
    }
    // A chain that stops early in one face is cut there in all of them.
    let whole = |image: &fmt_swtor::dds::Decoded| {
        let fits = |(i, level): &(usize, &Vec<u8>)| {
            level.len() == level_bytes(size, *i as u32 + 1) && size >> (i + 1) > 0
        };
        image.mips.iter().enumerate().take_while(fits).count()
    };
    let lower = images.iter().map(whole).min().unwrap_or(0);
    let mut out = Vec::with_capacity(images.len() * chain_bytes(size, lower as u32 + 1));
    for image in &images {
        out.extend_from_slice(&image.rgba);
        for level in &image.mips[..lower] {
            out.extend_from_slice(level);
        }
    }
    Ok((size, out))
}

/// The bytes of one level of a square RGBA8 face `size` texels a side.
fn level_bytes(size: u32, level: u32) -> usize {
    let side = (size >> level).max(1) as usize;
    side * side * 4
}

/// The bytes of a face's first `levels` levels.
fn chain_bytes(size: u32, levels: u32) -> usize {
    (0..levels).map(|level| level_bytes(size, level)).sum()
}

/// How many levels each face of [`environment_faces`] holds: at least 1.
pub fn environment_levels(size: u32, faces: &[u8]) -> u32 {
    (1..=size.max(1).ilog2() + 1)
        .find(|&levels| 6 * chain_bytes(size, levels) == faces.len())
        .unwrap_or(1)
}

/// Reads a cubic 3D colour-grading LUT (`color_lookup_table`) as `(size, rgba)`
/// for a `size × size × size` RGBA8 3D texture.
pub fn color_cube(files: &dyn Files, name: &str) -> Result<(u32, Vec<u8>), String> {
    let path = art_texture(name);
    let bytes = files
        .read(&path)
        .ok_or_else(|| format!("{path}: not in the install"))??;
    let vol = fmt_swtor::dds::read_volume(&bytes)?;
    if vol.width != vol.height || vol.width != vol.depth {
        return Err(format!(
            "{path}: expected a cubic LUT, got {}x{}x{}",
            vol.width, vol.height, vol.depth
        ));
    }
    Ok((vol.width, vol.rgba))
}

/// One room's spatial bounds (in metres, game axes x right, y forward, z up)
/// and the lighting profile it uses when the player stands inside it.
#[derive(Debug, Clone, PartialEq)]
pub struct RoomZone {
    pub room: String,
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub lighting: Lighting,
}

impl RoomZone {
    /// Distance in metres from `point` (game axes) to this room's bounds;
    /// zero when inside.
    pub fn distance(&self, point: [f32; 3]) -> f32 {
        distance_to(point, (self.min, self.max))
    }

    /// How far `point` is inside this room's bounds, in metres: the distance
    /// to the nearest face. It is zero or negative when the point is outside.
    pub fn depth(&self, point: [f32; 3]) -> f32 {
        (0..3)
            .map(|axis| (point[axis] - self.min[axis]).min(self.max[axis] - point[axis]))
            .fold(f32::INFINITY, f32::min)
    }

    /// Rough volume of the room's bounding box, used to prefer a smaller
    /// enclosed room over an outer hull when bounding boxes overlap.
    pub fn volume(&self) -> f32 {
        let dx = (self.max[0] - self.min[0]).max(0.1);
        let dy = (self.max[1] - self.min[1]).max(0.1);
        let dz = (self.max[2] - self.min[2]).max(0.1);
        dx * dy * dz
    }

    /// Expands this room's bounds to include `min..=max` (metres, game axes).
    pub fn expand_with_bounds(&mut self, min: [f32; 3], max: [f32; 3]) {
        for axis in 0..3 {
            if min[axis].is_finite() {
                self.min[axis] = self.min[axis].min(min[axis]);
            }
            if max[axis].is_finite() {
                self.max[axis] = self.max[axis].max(max[axis]);
            }
        }
    }
}

/// Computes per-room world-space mesh bounds (`lowercase_room -> (min, max)`
/// in metres) from loaded [`crate::areas::Placed`] models and their
/// [`crate::areas::PlacedPart`] world AABBs.
///
/// Uses a per-axis Tukey IQR fence on part centres so room shell meshes placed
/// at the origin are included at full geometry extent while stray far-away
/// outlier props do not blow up a room's box.
pub fn room_mesh_bounds_from_parts(
    placed: &[crate::areas::Placed],
    parts: &[crate::areas::PlacedPart],
) -> std::collections::HashMap<String, ([f32; 3], [f32; 3])> {
    let mut by_room: std::collections::HashMap<String, Vec<([f32; 3], [f32; 3])>> =
        Default::default();
    for part in parts {
        let Some(p) = placed.get(part.placement) else {
            continue;
        };
        if p.room.is_empty()
            || is_backdrop_room(&p.room)
            || is_global_room(&p.room)
            || p.room.starts_with("__")
        {
            continue;
        }
        let b = part.bounds;
        if !b.min.iter().all(|v| v.is_finite()) || !b.max.iter().all(|v| v.is_finite()) {
            continue;
        }
        by_room
            .entry(p.room.to_ascii_lowercase())
            .or_default()
            .push((b.min, b.max));
    }
    let mut out = std::collections::HashMap::with_capacity(by_room.len());
    for (room, boxes) in by_room {
        if let Some(bounds) = room_bounds_from_boxes(&boxes) {
            out.insert(room, bounds);
        }
    }
    out
}

fn room_bounds_from_boxes(boxes: &[([f32; 3], [f32; 3])]) -> Option<([f32; 3], [f32; 3])> {
    if boxes.is_empty() {
        return None;
    }
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    if boxes.len() < 4 {
        for (lo, hi) in boxes {
            for axis in 0..3 {
                min[axis] = min[axis].min(lo[axis]);
                max[axis] = max[axis].max(hi[axis]);
            }
        }
        return Some((min, max));
    }
    let mut values: Vec<f32> = Vec::with_capacity(boxes.len());
    let mut fence_lo = [0.0f32; 3];
    let mut fence_hi = [0.0f32; 3];
    for axis in 0..3 {
        values.clear();
        values.extend(boxes.iter().map(|(lo, hi)| 0.5 * (lo[axis] + hi[axis])));
        let last = values.len() - 1;
        let q1_idx = (last as f32 * 0.25).round() as usize;
        let q3_idx = (last as f32 * 0.75).round() as usize;
        let (_, &mut q1, right) = values.select_nth_unstable_by(q1_idx, f32::total_cmp);
        let q3 = if q3_idx == q1_idx {
            q1
        } else {
            *right
                .select_nth_unstable_by(q3_idx - q1_idx - 1, f32::total_cmp)
                .1
        };
        let margin = (q3 - q1).max(10.0) * 1.5;
        fence_lo[axis] = q1 - margin;
        fence_hi[axis] = q3 + margin;
    }
    const LARGE_SHELL_DIAGONAL_M: f32 = 15.0;
    let mut any = false;
    for (lo, hi) in boxes {
        let dx = hi[0] - lo[0];
        let dy = hi[1] - lo[1];
        let dz = hi[2] - lo[2];
        let is_large_shell =
            dx * dx + dy * dy + dz * dz > LARGE_SHELL_DIAGONAL_M * LARGE_SHELL_DIAGONAL_M;
        let inside = is_large_shell
            || (0..3).all(|a| {
                let c = 0.5 * (lo[a] + hi[a]);
                c >= fence_lo[a] && c <= fence_hi[a]
            });
        if inside {
            any = true;
            for axis in 0..3 {
                min[axis] = min[axis].min(lo[axis]);
                max[axis] = max[axis].max(hi[axis]);
            }
        }
    }
    if !any {
        for (lo, hi) in boxes {
            for axis in 0..3 {
                min[axis] = min[axis].min(lo[axis]);
                max[axis] = max[axis].max(hi[axis]);
            }
        }
    }
    Some((min, max))
}

/// Refines room zone bounding boxes using actual world-space mesh bounds per
/// room (lowercased room name -> `(min, max)` in metres), replacing origin-only
/// prop boxes with real geometry extents while preserving the area-wide outdoor
/// fallback zone.
pub fn refine_room_zones_with_mesh_bounds(
    zones: &mut [RoomZone],
    mesh_bounds: &std::collections::HashMap<String, ([f32; 3], [f32; 3])>,
) {
    const VERTICAL_PAD_M: f32 = 0.5;
    for zone in zones.iter_mut() {
        let key = zone.room.to_ascii_lowercase();
        if key == "area" && zone.lighting.outdoor {
            continue;
        }
        if let Some(&(min, max)) = mesh_bounds.get(&key)
            && min.iter().all(|v| v.is_finite())
            && max.iter().all(|v| v.is_finite())
        {
            zone.min = [min[0], min[1] - VERTICAL_PAD_M, min[2]];
            zone.max = [max[0], max[1] + VERTICAL_PAD_M, max[2]];
        }
    }
}

/// Whether `room` is a global/everywhere room whose lights and objects apply
/// across the area regardless of portal connectivity.
pub fn is_global_room(room: &str) -> bool {
    room.eq_ignore_ascii_case("_everywhere_")
        || room.eq_ignore_ascii_case("*everywhere*")
        || room.eq_ignore_ascii_case("default")
}

/// Returns whether a lamp in `lamp_room` at `lamp_pos` with radius `lamp_range`
/// reaches a direct doorway portal connecting `active_room` (or an outdoor room
/// when `active_is_outdoor_fallback` is true) to `lamp_room`.
///
/// This keeps 1-hop lamps whose light volume physically spills through an open
/// doorway into the active room lit even when the camera turns away from the
/// doorway, without allowing lamps behind solid walls to bleed through.
pub fn lamp_spills_through_direct_portal(
    portals: &[RoomPortal],
    active_room: &str,
    active_is_outdoor_fallback: bool,
    outdoor_rooms: &std::collections::HashSet<String>,
    lamp_room: &str,
    lamp_pos: [f32; 3],
    lamp_range: f32,
) -> bool {
    if lamp_range <= 0.0 || portals.is_empty() {
        return false;
    }
    for portal in portals {
        let Some(other) = portal.other_room(lamp_room) else {
            continue;
        };
        let connects_active =
            other == active_room || (active_is_outdoor_fallback && outdoor_rooms.contains(other));
        if connects_active && portal.distance_to_point(lamp_pos) <= lamp_range {
            return true;
        }
    }
    false
}

/// Distance in metres above which a single-frame position delta is treated as
/// a teleport or hard camera cut rather than continuous movement.
pub const ROOM_TELEPORT_DISTANCE_M: f32 = 20.0;

/// Unified room tracker shared by the player, NPCs, and cutscene cameras.
///
/// Resolution order:
/// 1. Doorway portal crossings (`\engine\portal.p`) during continuous movement.
/// 2. The owning room of the solid floor collider underfoot (for spawns,
///    teleports, missed portals, and stacked/overlapping cave rooms), guarded
///    against shared exterior hull floors overriding interior rooms and
///    against portal-threshold floor-slab bounce.
/// 3. Sticky room bounds (`zone_at_sticky`) as fallback, with early release
///    for both outdoor and indoor rooms when a portal was missed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoomTracker {
    pub current_zone: Option<usize>,
    pub last_pos: Option<[f32; 3]>,
}

impl RoomTracker {
    pub fn reset(&mut self) {
        self.current_zone = None;
        self.last_pos = None;
    }

    /// Advances the tracker to `pos` (world metres) and returns the active
    /// zone index, if any.
    #[allow(clippy::too_many_arguments)]
    pub fn update<Z>(
        &mut self,
        zones: &[Z],
        zone_of: impl Fn(&Z) -> &RoomZone,
        portals: &[RoomPortal],
        outdoor_rooms: &std::collections::HashSet<String>,
        known_indoor_rooms: &std::collections::HashSet<String>,
        pos: [f32; 3],
        floor_room: Option<&str>,
        hard_reset: bool,
    ) -> Option<usize> {
        if zones.is_empty() {
            self.reset();
            return None;
        }
        let jumped = self.last_pos.is_some_and(|prev| {
            let d = sub3(pos, prev);
            dot3(d, d) > ROOM_TELEPORT_DISTANCE_M * ROOM_TELEPORT_DISTANCE_M
        });
        if hard_reset || jumped {
            self.current_zone = None;
            self.last_pos = None;
        }
        if self.current_zone.is_some_and(|idx| idx >= zones.len()) {
            self.current_zone = None;
        }
        let prev_pos = self.last_pos;
        self.last_pos = Some(pos);

        let find_zone = |room: &str| -> Option<usize> {
            zones
                .iter()
                .position(|z| zone_of(z).room.eq_ignore_ascii_case(room))
        };
        let outdoor_area_zone = || -> Option<usize> {
            zones.iter().position(|z| {
                let rz = zone_of(z);
                rz.room.eq_ignore_ascii_case("Area") && rz.lighting.outdoor
            })
        };
        let rooms_joined = |room_a: &str, a_is_outdoor_fallback: bool, room_b: &str| -> bool {
            portals.iter().any(|p| {
                p.other_room(room_b).is_some_and(|other| {
                    other.eq_ignore_ascii_case(room_a)
                        || (a_is_outdoor_fallback
                            && (outdoor_rooms.contains(other)
                                || !known_indoor_rooms.contains(other)))
                })
            })
        };

        // 1. Primary trigger: doorway portal crossing during continuous motion.
        if let (Some(cur_idx), Some(prev)) = (self.current_zone, prev_pos)
            && !portals.is_empty()
        {
            let delta = sub3(pos, prev);
            if dot3(delta, delta) > 1e-6 {
                let cur_z = zone_of(&zones[cur_idx]);
                let cur_is_outdoor_fallback =
                    cur_z.room.eq_ignore_ascii_case("area") && cur_z.lighting.outdoor;
                if let Some(next_room) = portal_crossed(
                    portals,
                    &cur_z.room,
                    cur_is_outdoor_fallback,
                    outdoor_rooms,
                    known_indoor_rooms,
                    prev,
                    pos,
                ) {
                    let resolved = find_zone(next_room).or_else(|| {
                        let outside = outdoor_rooms.contains(next_room)
                            || !known_indoor_rooms.contains(next_room);
                        outside.then(outdoor_area_zone).flatten()
                    });
                    if let Some(idx) = resolved {
                        self.current_zone = Some(idx);
                        return Some(idx);
                    }
                }
            }
        }

        // 2. Floor collider owning room: authoritative on spawns/teleports,
        //    stacked caves, and missed portals, while guarding against shared
        //    exterior hull floors and doorway floor-slab bounce.
        if let Some(floor) = floor_room
            && !floor.is_empty()
            && !is_global_room(floor)
            && let Some(floor_idx) = find_zone(floor)
        {
            let floor_z = zone_of(&zones[floor_idx]);
            if !floor_z.lighting.outdoor {
                match self.current_zone {
                    None => {
                        if floor_z.distance(pos) <= INDOOR_DOORWAY_MARGIN_M {
                            self.current_zone = Some(floor_idx);
                            return Some(floor_idx);
                        }
                    }
                    Some(cur_idx) if cur_idx == floor_idx => {
                        return Some(cur_idx);
                    }
                    Some(cur_idx) => {
                        let cur_z = zone_of(&zones[cur_idx]);
                        let cur_is_outdoor_fallback =
                            cur_z.room.eq_ignore_ascii_case("area") && cur_z.lighting.outdoor;
                        let joined =
                            rooms_joined(&cur_z.room, cur_is_outdoor_fallback, &floor_z.room);
                        let accept = if cur_z.lighting.outdoor {
                            // Walking from outdoors onto an indoor floor (e.g.
                            // cave mouth or tomb floor): accept when within
                            // doorway reach of the room, unless a portal
                            // connects them and we haven't stepped inside yet.
                            if joined {
                                floor_z.depth(pos) >= ROOM_SWITCH_MARGIN_M
                            } else {
                                floor_z.distance(pos) <= INDOOR_DOORWAY_MARGIN_M
                            }
                        } else if !joined {
                            // Two indoor rooms not linked by a portal (stacked
                            // cave or missing portal): accept immediately when
                            // within doorway reach of the floor's room.
                            floor_z.distance(pos) <= INDOOR_DOORWAY_MARGIN_M
                        } else {
                            // Two portal-linked indoor rooms: avoid bouncing
                            // back on a floor slab that extends slightly past
                            // the doorway plane; only correct if clearly inside
                            // the floor's room and outside the current room.
                            floor_z.depth(pos) >= ROOM_SWITCH_MARGIN_M && cur_z.depth(pos) < 0.0
                        };
                        if accept {
                            self.current_zone = Some(floor_idx);
                            return Some(floor_idx);
                        }
                    }
                }
            } else {
                // Outdoor floor collider (e.g. shared ship exterior hull or
                // outdoor bridge): accept only if room boxes do not place the
                // point inside an indoor room.
                let box_best = zone_at_iter(zones.iter().map(&zone_of), pos);
                let box_is_indoor = box_best.is_some_and(|i| !zone_of(&zones[i]).lighting.outdoor);
                if !box_is_indoor {
                    if self.current_zone.is_none() || self.current_zone == Some(floor_idx) {
                        self.current_zone = Some(floor_idx);
                        return Some(floor_idx);
                    }
                    if let Some(cur_idx) = self.current_zone {
                        let cur_z = zone_of(&zones[cur_idx]);
                        if cur_z.distance(pos) > INDOOR_DOORWAY_MARGIN_M + ROOM_SWITCH_MARGIN_M {
                            self.current_zone = Some(floor_idx);
                            return Some(floor_idx);
                        }
                    }
                }
            }
        }

        // 3. Portal-zone stickiness with early release for missed portals in
        //    both outdoor and indoor rooms.
        if let Some(cur_idx) = self.current_zone
            && !portals.is_empty()
        {
            let cur_z = zone_of(&zones[cur_idx]);
            let cur_is_outdoor_fallback =
                cur_z.room.eq_ignore_ascii_case("area") && cur_z.lighting.outdoor;
            if cur_z.distance(pos) <= 15.0
                && (cur_is_outdoor_fallback
                    || portals.iter().any(|p| p.other_room(&cur_z.room).is_some()))
            {
                let mut release = false;
                if let Some(best_idx) = zone_at_iter(zones.iter().map(&zone_of), pos)
                    && best_idx != cur_idx
                {
                    let best_z = zone_of(&zones[best_idx]);
                    if best_z.depth(pos) >= ROOM_SWITCH_MARGIN_M {
                        let joined =
                            rooms_joined(&cur_z.room, cur_is_outdoor_fallback, &best_z.room);
                        if cur_z.lighting.outdoor && !best_z.lighting.outdoor {
                            if !joined {
                                release = true;
                            }
                        } else if !cur_z.lighting.outdoor && !best_z.lighting.outdoor {
                            let cur_dist = cur_z.distance(pos);
                            if (!joined && cur_dist > ROOM_SWITCH_MARGIN_M)
                                || cur_dist > INDOOR_DOORWAY_MARGIN_M + ROOM_SWITCH_MARGIN_M
                            {
                                release = true;
                            }
                        }
                    }
                }
                if !release {
                    return Some(cur_idx);
                }
            }
        }

        // 4. Fallback: sticky room bounding boxes.
        let picked = zone_at_sticky(zones.iter().map(&zone_of), pos, self.current_zone);
        self.current_zone = picked;
        picked
    }
}

fn is_backdrop_room(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("sky") || lower == "space"
}

/// Builds room zones from an already-parsed area without re-reading `.dat` files.
/// The environment blend each room's lighting profile names
/// (`envmaterial_index`), by room name. The number is a blend's id in the
/// area's blend list ([`fmt_swtor::area::environment_blends`]). A room whose
/// profile names none, or which has no profile, is left out. A room whose
/// scheme is missing from the area's settings reads the `Area` profile, the
/// same fallback the room's lighting uses.
pub fn room_env_blends(
    parsed: &crate::areas::ParsedArea,
) -> std::collections::HashMap<String, u32> {
    let Ok(profiles) = profiles_of(&parsed.area_bytes) else {
        return Default::default();
    };
    let mapped =
        rooms_to_profiles_with_schemes(&profiles, &parsed.area.rooms, &parsed.room_schemes);
    let area_fallback = profiles
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case("Area"));
    let mut out = std::collections::HashMap::new();
    for ((room, _), slot) in parsed.rooms.iter().zip(&mapped) {
        let profile = slot.and_then(|slot| profiles.get(slot)).or(area_fallback);
        if let Some(id) = profile
            .and_then(|p| p.text("envmaterial_index"))
            .and_then(|t| t.trim().parse::<u32>().ok())
        {
            out.insert(room.clone(), id);
        }
    }
    out
}

pub fn room_zones_from(parsed: &crate::areas::ParsedArea) -> Result<Vec<RoomZone>, String> {
    let profiles = profiles_of(&parsed.area_bytes)?;
    let mapped =
        rooms_to_profiles_with_schemes(&profiles, &parsed.area.rooms, &parsed.room_schemes);
    // Rooms whose section-2 `EnviroScheme` is missing from the area's settings
    // fall back to `"Area"`, matching the game's room-scheme lookup, while still
    // keeping their own room zone so portal-scoped `.lit` lamps work.
    let area_fallback = profiles
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case("Area"));
    let mut zones = Vec::new();
    let mut backdrop_zones = Vec::new();
    for ((room, instances), slot) in parsed.rooms.iter().zip(&mapped) {
        let profile = slot.and_then(|slot| profiles.get(slot)).or_else(|| {
            if is_backdrop_room(room)
                || room.eq_ignore_ascii_case("Default")
                || room.eq_ignore_ascii_case("_everywhere_")
            {
                return None;
            }
            area_fallback
        });
        let Some(profile) = profile else {
            continue;
        };
        let Some(Ok(instances)) = instances else {
            continue;
        };
        let Some((min, max)) = props_box(instances) else {
            continue;
        };
        let zone = RoomZone {
            room: room.clone(),
            min: min.map(|v| v * GR2_TO_METRES),
            max: max.map(|v| v * GR2_TO_METRES),
            lighting: Lighting::of(profile),
        };
        if is_backdrop_room(room) {
            backdrop_zones.push(zone);
        } else {
            zones.push(zone);
        }
    }
    if zones.is_empty() {
        return Ok(backdrop_zones);
    }
    // Outdoor planets (such as Tython) store their planet-wide daylight
    // profile (`is_outdoor = true`, named `Area`). Always add an area-wide
    // outdoor fallback zone spanning the map's non-backdrop rooms so gaps
    // between outdoor room bounds never pull outdoor players into a nearby
    // indoor room's profile.
    if let Some(outdoor_profile) = profiles
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case("Area") && p.flag("is_outdoor").unwrap_or(false))
    {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for (room, instances) in &parsed.rooms {
            if is_backdrop_room(room) {
                continue;
            }
            if let Some(Ok(instances)) = instances
                && let Some((lo, hi)) = props_box(instances)
            {
                for axis in 0..3 {
                    min[axis] = min[axis].min(lo[axis] * GR2_TO_METRES);
                    max[axis] = max[axis].max(hi[axis] * GR2_TO_METRES);
                }
            }
        }
        if min[0].is_finite() {
            zones.push(RoomZone {
                room: outdoor_profile.name.clone(),
                min,
                max,
                lighting: Lighting::of(outdoor_profile),
            });
        }
    }
    Ok(zones)
}

/// A dynamic point light declared inside an area's `\engine\fxplaceable.fxp`
/// `.fxspec` (`_fxLightList`), placed in Bevy metres and scoped to its room.
#[derive(Debug, Clone, PartialEq)]
pub struct FxAreaLight {
    pub room: String,
    pub position: [f32; 3],
    pub colour: [f32; 3],
    pub intensity: f32,
    pub range: f32,
}

/// An effect a room places (`\engine\fxplaceable.fxp`): its `.fxspec` and
/// where it stands, in metres and degrees as a placed model's are.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedEffect {
    pub spec: String,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
}

/// How near the camera has to be for a placed effect that states no distance
/// of its own, in metres.
pub const EFFECT_REACH_M: f32 = 500.0;

/// When a placed effect starts, and when it starts again. The values are the
/// effect's own settings, or the game's for a setting it leaves out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectRules {
    /// Seconds from one start to the next. An effect with 0 starts once and
    /// plays until the camera leaves.
    pub again_s: f32,
    /// Up to this many seconds are added to `again_s` by chance.
    pub again_random_s: f32,
    /// Each start is moved by chance up to this far along each axis, in metres
    /// before the effect's own scale.
    pub spread: [f32; 3],
    /// The camera has to be at least this far away, in metres.
    pub min_m: f32,
    /// The camera has to be nearer than this, in metres. `None` when the
    /// effect does not say.
    pub max_m: Option<f32>,
    /// The effect plays without its sounds.
    pub mute: bool,
    /// It may also start while the camera looks away.
    pub offscreen: bool,
}

impl Default for EffectRules {
    fn default() -> Self {
        Self {
            again_s: 5.0,
            again_random_s: 0.0,
            spread: [0.0; 3],
            min_m: 0.0,
            max_m: None,
            mute: false,
            offscreen: false,
        }
    }
}

/// An effect a room places, with its room and its settings.
#[derive(Debug, Clone, PartialEq)]
pub struct RoomEffect {
    /// The room's name, in lower case.
    pub room: String,
    pub effect: PlacedEffect,
    pub rules: EffectRules,
}

/// The settings of an effect that a room places. Distances and offsets are
/// stored in units of 10 m.
const FX_AGAIN: u32 = 0xcc78_8e2d;
const FX_AGAIN_RANDOM: u32 = 0x53a4_748e;
const FX_SPREAD: u32 = 0xa70b_0443;
const FX_MIN_DISTANCE: u32 = 0x65d2_e050;
const FX_MAX_DISTANCE: u32 = 0x5896_dcbe;
const FX_MUTE: u32 = 0x1f3d_e3a4;
const FX_OFFSCREEN: u32 = 0xdf62_751e;
const FX_PAUSED: u32 = 0x4c77_7864;

fn effect_rules(inst: &area::Instance) -> EffectRules {
    let base = EffectRules::default();
    let number = |id| f32_prop(inst, id).filter(|v| v.is_finite());
    let on = |id| matches!(prop(inst, id), Some(area::Prop::Bool(true)));
    EffectRules {
        again_s: number(FX_AGAIN).map_or(base.again_s, |v| v.max(0.0)),
        again_random_s: number(FX_AGAIN_RANDOM).map_or(0.0, |v| v.max(0.0)),
        spread: match prop(inst, FX_SPREAD) {
            Some(area::Prop::Vec3(v)) if v.iter().all(|x| x.is_finite()) => {
                v.map(|x| x * GR2_TO_METRES)
            }
            _ => base.spread,
        },
        min_m: number(FX_MIN_DISTANCE).map_or(0.0, |v| v.max(0.0) * GR2_TO_METRES),
        max_m: number(FX_MAX_DISTANCE).map(|v| v * GR2_TO_METRES),
        mute: on(FX_MUTE),
        offscreen: on(FX_OFFSCREEN),
    }
}

/// The effect one instance of a room is, where it stands in the area.
fn placed_effect(
    objects: &std::collections::HashMap<u64, &area::Instance>,
    inst: &area::Instance,
) -> Option<PlacedEffect> {
    let spec = text_prop(inst, FX_PLACEABLE_SPEC)?;
    let spec = spec.trim();
    if spec.is_empty() {
        return None;
    }
    let (at, turn, scale) = crate::spawners::world_placement(objects, inst);
    Some(PlacedEffect {
        spec: spec.to_string(),
        position: at.to_array().map(|v| v * GR2_TO_METRES),
        rotation: crate::spawners::turn_degrees(turn),
        scale,
    })
}

/// The effect instances among one room's `instances`.
fn effect_instances<'a>(
    assets: &'a std::collections::HashMap<u64, &'a str>,
    instances: &'a [area::Instance],
) -> impl Iterator<Item = &'a area::Instance> {
    instances.iter().filter(|inst| {
        assets
            .get(&inst.asset)
            .is_some_and(|asset| asset.to_ascii_lowercase().ends_with("fxplaceable.fxp"))
    })
}

/// The effects `room` places, in the order it lists them.
pub fn placed_effects_from(parsed: &crate::areas::ParsedArea, room: &str) -> Vec<PlacedEffect> {
    let assets = parsed.area.asset_map();
    let Some(instances) = parsed
        .rooms
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(room))
        .and_then(|(_, instances)| instances.as_ref()?.as_ref().ok())
    else {
        return vec![];
    };
    let objects = instances.iter().map(|i| (i.id, i)).collect();
    effect_instances(&assets, instances)
        .filter_map(|inst| placed_effect(&objects, inst))
        .collect()
}

/// The effects all rooms of an area place, with their settings. One that its
/// room keeps switched off is left out.
pub fn room_effects_from(parsed: &crate::areas::ParsedArea) -> Vec<RoomEffect> {
    let assets = parsed.area.asset_map();
    let mut out = vec![];
    for (room, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        let objects = instances.iter().map(|i| (i.id, i)).collect();
        let room = room.to_ascii_lowercase();
        out.extend(
            effect_instances(&assets, instances)
                .filter(|inst| !matches!(prop(inst, FX_PAUSED), Some(area::Prop::Bool(true))))
                .filter_map(|inst| {
                    Some(RoomEffect {
                        room: room.clone(),
                        effect: placed_effect(&objects, inst)?,
                        rules: effect_rules(inst),
                    })
                }),
        );
    }
    out
}

/// Builds a bidirectional room-to-room portal adjacency map (lowercased room
/// names) from `\engine\portal.p` instances in `parsed`.
pub fn room_portals_from(
    parsed: &crate::areas::ParsedArea,
) -> std::collections::HashMap<String, std::collections::HashSet<String>> {
    let mut adj: std::collections::HashMap<String, std::collections::HashSet<String>> =
        std::collections::HashMap::new();
    let assets = parsed.area.asset_map();
    for (room, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        let from = room.to_ascii_lowercase();
        for inst in instances {
            let Some(&asset) = assets.get(&inst.asset) else {
                continue;
            };
            if !asset.eq_ignore_ascii_case(PORTAL_ASSET) {
                continue;
            }
            let Some(target) = text_prop(inst, PORTAL_TARGET) else {
                continue;
            };
            // Portal target strings have the form `"<room_id> <room_name>"`.
            let Some(to) = target.split_whitespace().last() else {
                continue;
            };
            let to = to.to_ascii_lowercase();
            if to.is_empty() || to == from {
                continue;
            }
            adj.entry(from.clone()).or_default().insert(to.clone());
            adj.entry(to).or_default().insert(from.clone());
        }
    }
    adj
}

/// World-space doorway rectangle extracted from a `\engine\portal.p` instance.
///
/// Each portal is authored as a unit 1x1 quad in its local XZ plane, scaled
/// and oriented into world metres, connecting `from` (the owning room) and `to`
/// (`PortalTarget`).
#[derive(Debug, Clone, PartialEq)]
pub struct RoomPortal {
    pub from: String,
    pub to: String,
    pub center: [f32; 3],
    pub corners: [[f32; 3]; 4],
    pub normal: [f32; 3],
    pub axis_u: [f32; 3],
    pub axis_v: [f32; 3],
    pub half_extents_xz: [f32; 2],
}

impl RoomPortal {
    /// Returns the other room connected by this portal if `room` is
    /// one of its two sides (case-insensitive).
    pub fn other_room(&self, room: &str) -> Option<&str> {
        if self.from.eq_ignore_ascii_case(room) {
            Some(self.to.as_str())
        } else if self.to.eq_ignore_ascii_case(room) {
            Some(self.from.as_str())
        } else {
            None
        }
    }

    /// Distance from `point` (world metres) to this portal rectangle.
    pub fn distance_to_point(&self, point: [f32; 3]) -> f32 {
        let dx = point[0] - self.center[0];
        let dy = point[1] - self.center[1];
        let dz = point[2] - self.center[2];
        let u = dx * self.axis_u[0] + dy * self.axis_u[1] + dz * self.axis_u[2];
        let v = dx * self.axis_v[0] + dy * self.axis_v[1] + dz * self.axis_v[2];
        let n = dx * self.normal[0] + dy * self.normal[1] + dz * self.normal[2];
        let cu = (u.abs() - self.half_extents_xz[0]).max(0.0);
        let cv = (v.abs() - self.half_extents_xz[1]).max(0.0);
        (cu * cu + cv * cv + n * n).sqrt()
    }
}

fn norm3(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    let len_sq = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if len_sq > 1e-10 {
        let inv = len_sq.sqrt().recip();
        [v[0] * inv, v[1] * inv, v[2] * inv]
    } else {
        fallback
    }
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Extracts world-space doorway quads for all `\engine\portal.p` instances in
/// `parsed` that target another room.
pub fn room_portal_quads_from(parsed: &crate::areas::ParsedArea) -> Vec<RoomPortal> {
    let mut out = Vec::new();
    let assets = parsed.area.asset_map();
    for (room, instances) in &parsed.rooms {
        let Some(Ok(instances)) = instances else {
            continue;
        };
        let from = room.to_ascii_lowercase();
        let objects: std::collections::HashMap<u64, &fmt_swtor::area::Instance> =
            instances.iter().map(|i| (i.id, i)).collect();
        for inst in instances {
            let Some(&asset) = assets.get(&inst.asset) else {
                continue;
            };
            if !asset.eq_ignore_ascii_case(PORTAL_ASSET) {
                continue;
            }
            let Some(target) = text_prop(inst, PORTAL_TARGET) else {
                continue;
            };
            let Some(to) = target.split_whitespace().last() else {
                continue;
            };
            let to = to.to_ascii_lowercase();
            if to.is_empty() || to == from {
                continue;
            }
            let (at, turn, scale) = crate::spawners::world_placement(&objects, inst);
            let center = at.to_array().map(|v| v * GR2_TO_METRES);
            let half_u = 0.5 * scale[0].abs() * GR2_TO_METRES;
            let half_v = 0.5 * scale[2].abs() * GR2_TO_METRES;
            let axis_u = norm3(
                turn.rotate(fmt_swtor::math::V3::new(1.0, 0.0, 0.0))
                    .to_array(),
                [1.0, 0.0, 0.0],
            );
            let axis_v = norm3(
                turn.rotate(fmt_swtor::math::V3::new(0.0, 0.0, 1.0))
                    .to_array(),
                [0.0, 0.0, 1.0],
            );
            let normal = norm3(
                turn.rotate(fmt_swtor::math::V3::new(0.0, 1.0, 0.0))
                    .to_array(),
                [0.0, 1.0, 0.0],
            );
            let local_corners = [
                (-0.5_f32, -0.5_f32),
                (0.5_f32, -0.5_f32),
                (0.5_f32, 0.5_f32),
                (-0.5_f32, 0.5_f32),
            ];
            let corners = local_corners.map(|(lx, lz)| {
                let local = fmt_swtor::math::V3::new(lx * scale[0], 0.0, lz * scale[2]);
                let world = (at + turn.rotate(local)).to_array();
                world.map(|v| v * GR2_TO_METRES)
            });
            out.push(RoomPortal {
                from: from.clone(),
                to,
                center,
                corners,
                normal,
                axis_u,
                axis_v,
                half_extents_xz: [half_u, half_v],
            });
        }
    }
    out
}

/// Checks whether moving from `prev` to `next` (world metres) crosses any portal
/// touching `current_room`, returning the destination room name (lowercase) for
/// the earliest crossing along the segment.
///
/// When `current_is_outdoor_fallback` is true (the player is in the area-wide
/// outdoor fallback zone), portals attached to any room in `outdoor_rooms` or
/// any room without its own indoor zone also count as touching the current room.
pub fn portal_crossed<'a>(
    portals: &'a [RoomPortal],
    current_room: &str,
    current_is_outdoor_fallback: bool,
    outdoor_rooms: &std::collections::HashSet<String>,
    known_indoor_rooms: &std::collections::HashSet<String>,
    prev: [f32; 3],
    next: [f32; 3],
) -> Option<&'a str> {
    const FRAME_MARGIN_M: f32 = 0.35;
    let directed_pairs: std::collections::HashSet<(&str, &str)> = portals
        .iter()
        .map(|p| (p.from.as_str(), p.to.as_str()))
        .collect();
    let mut best: Option<(f32, &'a str)> = None;
    for portal in portals {
        let target = if portal.from.eq_ignore_ascii_case(current_room) {
            portal.to.as_str()
        } else if portal.to.eq_ignore_ascii_case(current_room)
            && !directed_pairs.contains(&(portal.to.as_str(), portal.from.as_str()))
        {
            // Unpaired one-way portal fallback (e.g. areas authored with only
            // one portal quad per doorway).
            portal.from.as_str()
        } else if current_is_outdoor_fallback {
            let from_is_outdoor =
                outdoor_rooms.contains(&portal.from) || !known_indoor_rooms.contains(&portal.from);
            let to_is_outdoor =
                outdoor_rooms.contains(&portal.to) || !known_indoor_rooms.contains(&portal.to);
            if from_is_outdoor && !to_is_outdoor {
                portal.to.as_str()
            } else if to_is_outdoor
                && !from_is_outdoor
                && !directed_pairs.contains(&(portal.to.as_str(), portal.from.as_str()))
            {
                portal.from.as_str()
            } else {
                continue;
            }
        } else {
            continue;
        };

        let d0 = dot3(sub3(prev, portal.center), portal.normal);
        let d1 = dot3(sub3(next, portal.center), portal.normal);
        let crossed = (d0 > 0.0 && d1 <= 0.0) || (d0 < 0.0 && d1 >= 0.0);
        if !crossed || (d0 - d1).abs() <= 1e-6 {
            continue;
        }
        let t = (d0 / (d0 - d1)).clamp(0.0, 1.0);
        let hit = [
            prev[0] + t * (next[0] - prev[0]),
            prev[1] + t * (next[1] - prev[1]),
            prev[2] + t * (next[2] - prev[2]),
        ];
        let delta = sub3(hit, portal.center);
        let u = dot3(delta, portal.axis_u).abs();
        let v = dot3(delta, portal.axis_v).abs();
        if u <= portal.half_extents_xz[0] + FRAME_MARGIN_M
            && v <= portal.half_extents_xz[1] + FRAME_MARGIN_M
            && best.is_none_or(|(best_t, _)| t < best_t)
        {
            best = Some((t, target));
        }
    }
    best.map(|(_, room)| room)
}

fn mul_mat4_vec4(m: &[[f32; 4]; 4], p: [f32; 3]) -> [f32; 4] {
    [
        m[0][0] * p[0] + m[1][0] * p[1] + m[2][0] * p[2] + m[3][0],
        m[0][1] * p[0] + m[1][1] * p[1] + m[2][1] * p[2] + m[3][1],
        m[0][2] * p[0] + m[1][2] * p[1] + m[2][2] * p[2] + m[3][2],
        m[0][3] * p[0] + m[1][3] * p[1] + m[2][3] * p[2] + m[3][3],
    ]
}

fn project_portal_ndc(
    portal: &RoomPortal,
    eye: [f32; 3],
    view_proj: &[[f32; 4]; 4],
    parent_rect: [f32; 4],
) -> Option<[f32; 4]> {
    // When the camera is straddling the doorway plane, keep the parent clip
    // rect so the adjoining room stays lit without near-plane clipping flicker.
    if portal.distance_to_point(eye) <= 0.6 {
        return Some(parent_rect);
    }
    const NEAR_W: f32 = 0.01;
    let mut poly: Vec<[f32; 4]> = portal
        .corners
        .iter()
        .map(|&c| mul_mat4_vec4(view_proj, c))
        .collect();
    let mut clipped: Vec<[f32; 4]> = Vec::with_capacity(8);
    if poly.is_empty() {
        return None;
    }
    let mut prev = poly[poly.len() - 1];
    let mut prev_in = prev[3] >= NEAR_W;
    for &curr in &poly {
        let curr_in = curr[3] >= NEAR_W;
        if curr_in != prev_in {
            let denom = curr[3] - prev[3];
            let t = if denom.abs() > 1e-6 {
                ((NEAR_W - prev[3]) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            clipped.push([
                prev[0] + t * (curr[0] - prev[0]),
                prev[1] + t * (curr[1] - prev[1]),
                prev[2] + t * (curr[2] - prev[2]),
                NEAR_W,
            ]);
        }
        if curr_in {
            clipped.push(curr);
        }
        prev = curr;
        prev_in = curr_in;
    }
    poly.clear();
    if clipped.len() < 3 {
        return None;
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for v in &clipped {
        let inv_w = v[3].recip();
        let nx = v[0] * inv_w;
        let ny = v[1] * inv_w;
        min_x = min_x.min(nx);
        min_y = min_y.min(ny);
        max_x = max_x.max(nx);
        max_y = max_y.max(ny);
    }
    let ix0 = parent_rect[0].max(min_x);
    let iy0 = parent_rect[1].max(min_y);
    let ix1 = parent_rect[2].min(max_x);
    let iy1 = parent_rect[3].min(max_y);
    if ix0 < ix1 && iy0 < iy1 {
        Some([ix0, iy0, ix1, iy1])
    } else {
        None
    }
}

/// Returns all rooms visible from `eye` through the area's `\engine\portal.p`
/// doorways at any portal depth, using recursive 2D NDC portal-frustum
/// clipping.
pub fn visible_rooms_through_portals(
    active_room: &str,
    active_is_outdoor_fallback: bool,
    outdoor_rooms: &std::collections::HashSet<String>,
    eye: [f32; 3],
    view_proj: [[f32; 4]; 4],
    portals: &[RoomPortal],
) -> std::collections::HashSet<String> {
    const MAX_PORTAL_DEPTH: usize = 32;
    let mut visible = std::collections::HashSet::new();
    visible.insert(active_room.to_string());

    let directed_pairs: std::collections::HashSet<(&str, &str)> = portals
        .iter()
        .map(|p| (p.from.as_str(), p.to.as_str()))
        .collect();
    let mut by_room: std::collections::HashMap<&str, Vec<&RoomPortal>> =
        std::collections::HashMap::new();
    for p in portals {
        by_room.entry(p.from.as_str()).or_default().push(p);
        if !directed_pairs.contains(&(p.to.as_str(), p.from.as_str())) {
            by_room.entry(p.to.as_str()).or_default().push(p);
        }
    }

    let mut best_rect: std::collections::HashMap<String, [f32; 4]> =
        std::collections::HashMap::new();
    let full_screen = [-1.0_f32, -1.0_f32, 1.0_f32, 1.0_f32];

    let mut stack: Vec<(String, [f32; 4], usize)> = Vec::new();
    best_rect.insert(active_room.to_string(), full_screen);
    stack.push((active_room.to_string(), full_screen, 0));
    if active_is_outdoor_fallback {
        for r in outdoor_rooms {
            visible.insert(r.clone());
            if r != active_room && by_room.contains_key(r.as_str()) {
                best_rect.insert(r.clone(), full_screen);
                stack.push((r.clone(), full_screen, 0));
            }
        }
    }

    while let Some((room, clip_rect, depth)) = stack.pop() {
        if depth >= MAX_PORTAL_DEPTH {
            continue;
        }
        let Some(room_portals) = by_room.get(room.as_str()) else {
            continue;
        };
        for &portal in room_portals {
            let Some(other) = portal.other_room(&room) else {
                continue;
            };
            let Some(next_rect) = project_portal_ndc(portal, eye, &view_proj, clip_rect) else {
                continue;
            };
            visible.insert(other.to_string());
            let subsumed = best_rect.get(other).is_some_and(|prev| {
                next_rect[0] >= prev[0] - 1e-4
                    && next_rect[1] >= prev[1] - 1e-4
                    && next_rect[2] <= prev[2] + 1e-4
                    && next_rect[3] <= prev[3] + 1e-4
            });
            if !subsumed {
                let merged = best_rect.get(other).map_or(next_rect, |prev| {
                    [
                        prev[0].min(next_rect[0]),
                        prev[1].min(next_rect[1]),
                        prev[2].max(next_rect[2]),
                        prev[3].max(next_rect[3]),
                    ]
                });
                best_rect.insert(other.to_string(), merged);
                stack.push((other.to_string(), next_rect, depth + 1));
            }
        }
    }
    visible
}

/// Returns the set of lowercase room names visible from the active room:
/// 1-hop `\engine\portal.p` neighbors and `RoomMeta::visible_rooms` are kept
/// unconditionally so oblique nearby doorways never pop out, while 2+ hop
/// portals use frustum-clipped recursive traversal
/// ([`visible_rooms_through_portals`]). Returns `None` when the active room is
/// outdoor or when the active room has neither a portal quad nor a
/// `room_visible_pvs` entry. Includes all `outdoor_rooms` only when an
/// outdoor room is reached.
pub fn visible_rooms_with_pvs(
    active_room: &str,
    active_is_outdoor_fallback: bool,
    outdoor_rooms: &std::collections::HashSet<String>,
    eye: [f32; 3],
    view_proj: [[f32; 4]; 4],
    portals: &[RoomPortal],
    room_visible_pvs: &std::collections::HashMap<String, Vec<String>>,
) -> Option<std::collections::HashSet<String>> {
    let active_lower = active_room.to_ascii_lowercase();
    let active_is_outdoor = active_is_outdoor_fallback || outdoor_rooms.contains(&active_lower);
    if active_is_outdoor {
        return None;
    }
    let has_portal = portals
        .iter()
        .any(|p| p.other_room(&active_lower).is_some());
    let has_pvs_entry = room_visible_pvs.contains_key(&active_lower);
    if !has_portal && !has_pvs_entry {
        return None;
    }

    let mut visible =
        visible_rooms_through_portals(&active_lower, false, outdoor_rooms, eye, view_proj, portals);
    for p in portals {
        if let Some(other) = p.other_room(&active_lower) {
            visible.insert(other.to_ascii_lowercase());
        }
    }
    if let Some(pvs) = room_visible_pvs.get(&active_lower) {
        for r in pvs {
            visible.insert(r.to_ascii_lowercase());
        }
    }
    if visible.iter().any(|r| outdoor_rooms.contains(r)) {
        for r in outdoor_rooms {
            visible.insert(r.clone());
        }
    }
    Some(visible)
}

/// Every room in `area_id` that carries a matched lighting profile and placed
/// geometry, in file order, for dynamic per-room lighting transitions.
pub fn room_zones(install: &Install, area_id: &str) -> Result<Vec<RoomZone>, String> {
    let parsed = crate::areas::ParsedArea::read(install, area_id)?;
    room_zones_from(&parsed)
}

/// Picks the best room zone for a player standing at `point` (metres, game
/// axes).
///
/// The nearest room wins, and among rooms the point is in or equally near, an
/// indoor room wins over an outdoor one, then the smaller room wins. That
/// order matters on a ship: the exterior room's props box encloses the whole
/// hull, so it is as near as the room the player stands in, and only the
/// indoor-first rule keeps an interior from being lit by the space outside it.
/// Same as [`zone_at`], taking any iterator of zone references so callers
/// with wrapper structs do not clone every zone on every frame.
pub fn zone_at_iter<'a>(
    zones: impl IntoIterator<Item = &'a RoomZone>,
    point: [f32; 3],
) -> Option<usize> {
    let rank = |zone: &RoomZone| {
        let d = zone.distance(point);
        let effective = if !zone.lighting.outdoor && d <= INDOOR_DOORWAY_MARGIN_M {
            0.0
        } else {
            d
        };
        (
            (effective * 20.0).round() as i32,
            zone.lighting.outdoor,
            (d * 20.0).round() as i32,
            (zone.volume() * 100.0) as i64,
        )
    };
    zones
        .into_iter()
        .enumerate()
        .min_by_key(|(_, zone)| rank(zone))
        .map(|(index, _)| index)
}

/// The outdoor room whose box holds `point`, the smallest when several do.
///
/// The area-wide `Area` zone is not a room and is left out. In an area that
/// has only that zone, an open courtyard with its own lighting keeps it.
pub fn outdoor_room_at<'a>(
    zones: impl IntoIterator<Item = &'a RoomZone>,
    point: [f32; 3],
) -> Option<usize> {
    zones
        .into_iter()
        .enumerate()
        .filter(|(_, z)| {
            z.lighting.outdoor && !z.room.eq_ignore_ascii_case("area") && z.distance(point) <= 0.0
        })
        .min_by(|a, b| a.1.volume().total_cmp(&b.1.volume()))
        .map(|(index, _)| index)
}

/// Whether any chain of doorways or visible-room lists leads from `room` to
/// an outdoor room. Names in `outdoor_rooms`, `portals` and
/// `room_visible_pvs` are lowercase.
pub fn leads_outdoors(
    room: &str,
    outdoor_rooms: &std::collections::HashSet<String>,
    portals: &[RoomPortal],
    room_visible_pvs: &std::collections::HashMap<String, Vec<String>>,
) -> bool {
    let start = room.to_ascii_lowercase();
    let mut seen = std::collections::HashSet::from([start.as_str()]);
    let mut open = vec![start.as_str()];
    while let Some(here) = open.pop() {
        if outdoor_rooms.contains(here) {
            return true;
        }
        let listed = room_visible_pvs
            .get(here)
            .into_iter()
            .flatten()
            .map(String::as_str);
        for next in portals
            .iter()
            .filter_map(|p| p.other_room(here))
            .chain(listed)
        {
            if seen.insert(next) {
                open.push(next);
            }
        }
    }
    false
}

/// How far in metres an indoor room's doorway reaches past its box.
///
/// `props_box` trims 5% off each side of a room's placed props, so a doorway
/// or stairwell between two interior rooms can sit a few metres outside both
/// trimmed boxes while still inside an enclosing outdoor hull box. Indoor
/// rooms win against outdoor fallback zones within this margin, while indoor
/// rooms are still ranked against each other by true distance.
pub const INDOOR_DOORWAY_MARGIN_M: f32 = 4.5;

/// How far in metres a point must be inside a new room's box, or beyond the
/// current room's reach, before [`zone_at_sticky`] changes room.
pub const ROOM_SWITCH_MARGIN_M: f32 = 0.5;

/// Picks the room zone for `point` like [`zone_at_iter`], but keeps
/// `current` until the point is clearly in another room.
///
/// The game lights everything with exactly one room's scheme and switches
/// at once, so a room choice that flips back and forth in a doorway would
/// flicker. The room changes only when the point is at least
/// [`ROOM_SWITCH_MARGIN_M`] inside the new room's box, or at least that far
/// beyond the current room's reach. An outdoor room's reach is its box; an
/// indoor room's reach also covers [`INDOOR_DOORWAY_MARGIN_M`] around it.
pub fn zone_at_sticky<'a, I>(zones: I, point: [f32; 3], current: Option<usize>) -> Option<usize>
where
    I: Iterator<Item = &'a RoomZone> + Clone,
{
    let best = zone_at_iter(zones.clone(), point)?;
    let Some(cur) = current.filter(|&cur| cur != best) else {
        return Some(best);
    };
    let (Some(cur_zone), Some(best_zone)) = (zones.clone().nth(cur), zones.clone().nth(best))
    else {
        return Some(best);
    };
    let reach = if cur_zone.lighting.outdoor {
        0.0
    } else {
        INDOOR_DOORWAY_MARGIN_M
    };
    if best_zone.depth(point) >= ROOM_SWITCH_MARGIN_M
        || cur_zone.distance(point) > reach + ROOM_SWITCH_MARGIN_M
    {
        Some(best)
    } else {
        Some(cur)
    }
}

pub fn zone_at(zones: &[RoomZone], point: [f32; 3]) -> Option<usize> {
    zone_at_iter(zones.iter(), point)
}

/// Whether a room some lighting names as its skyscene is a place of its own:
/// it has no camera to see it from, and its own lighting puts it under
/// another sky. The front end lights one room with the Imperial hangar the
/// character creator stands in as its sky.
pub fn place_not_sky(parsed: &crate::areas::ParsedArea, zones: &[RoomZone], room: &str) -> bool {
    let under_another = zones.iter().any(|zone| {
        zone.room.eq_ignore_ascii_case(room)
            && zone
                .lighting
                .skyscene_room
                .as_deref()
                .is_some_and(|sky| !sky.eq_ignore_ascii_case(room))
    });
    under_another && !has_sky_camera(parsed, room)
}

fn has_sky_camera(parsed: &crate::areas::ParsedArea, room: &str) -> bool {
    let assets = parsed.area.asset_map();
    parsed
        .rooms
        .iter()
        .find(|(r, _)| r.eq_ignore_ascii_case(room))
        .and_then(|(_, instances)| instances.as_ref()?.as_ref().ok())
        .is_some_and(|instances| {
            instances.iter().any(|inst| {
                assets
                    .get(&inst.asset)
                    .is_some_and(|a| a.to_ascii_lowercase().ends_with(".cam"))
            })
        })
}

/// Computes a skyscene room's camera anchor from an already-parsed area.
pub fn sky_anchor_from(parsed: &crate::areas::ParsedArea, room: &str) -> Option<[f32; 3]> {
    let (_, instances) = parsed
        .rooms
        .iter()
        .find(|(r, _)| r.eq_ignore_ascii_case(room))?;
    let instances = instances.as_ref()?.as_ref().ok()?;
    let assets = parsed.area.asset_map();
    for inst in instances {
        if let Some(&asset) = assets.get(&inst.asset)
            && asset.to_ascii_lowercase().ends_with(".cam")
            && let Some(pos) = inst.position()
        {
            return Some(pos.map(|v| v * GR2_TO_METRES));
        }
    }
    let (min, max) = props_box(instances)?;
    Some([
        (min[0] + max[0]) * 0.5 * GR2_TO_METRES,
        (min[1] + max[1]) * 0.5 * GR2_TO_METRES,
        (min[2] + max[2]) * 0.5 * GR2_TO_METRES,
    ])
}

/// The camera anchor of a skyscene room in metres (game axes): the position of
/// its `\engine\placeablecamera.cam` instance when present, or the centre of
/// its placed geometry. Skyscene models are shifted by `camera - anchor` so
/// stars, planets and skies surround the player from any room.
pub fn sky_anchor(install: &Install, area_id: &str, room: &str) -> Option<[f32; 3]> {
    let base = crate::areas::area_folder(area_id);
    let bytes = install.read(&format!("{base}/area.dat"))?.ok()?;
    let area = area::read_area(&bytes).ok()?;
    let rbytes = install.read(&format!("{base}/{room}.dat"))?.ok()?;
    let instances = area::read_room(&rbytes).ok()?;
    for inst in &instances {
        if let Some(asset) = area.asset(inst.asset)
            && asset.to_ascii_lowercase().ends_with(".cam")
            && let Some(pos) = inst.position()
        {
            return Some(pos.map(|v| v * GR2_TO_METRES));
        }
    }
    let (min, max) = props_box(&instances)?;
    Some([
        (min[0] + max[0]) * 0.5 * GR2_TO_METRES,
        (min[1] + max[1]) * 0.5 * GR2_TO_METRES,
        (min[2] + max[2]) * 0.5 * GR2_TO_METRES,
    ])
}

fn non_empty(text: Option<&str>) -> Option<String> {
    text.map(str::trim)
        .filter(|text| !text.is_empty() && !text.eq_ignore_ascii_case("<none>"))
        .map(str::to_string)
}

/// The lighting of the room a player arrives in.
///
/// `named` picks a profile by its room name instead, which is how one room's
/// light can be tried without walking there. A room whose placed props
/// surround the arrival point wins; otherwise the nearest room with a
/// profile does, and failing that the first profile in the file.
/// Selects the initial lighting profile from an already-parsed area.
pub fn of_area_from(
    parsed: &crate::areas::ParsedArea,
    named: Option<&str>,
    override_arrival: Option<[f32; 3]>,
) -> Result<Lighting, String> {
    let profiles = profiles_of(&parsed.area_bytes)?;
    if profiles.is_empty() {
        return Err("its area.dat carries no room lighting profile".into());
    }
    if let Some(name) = named
        && let Some(profile) = self::named(&profiles, name)
    {
        return Ok(Lighting::of(profile));
    }
    let point = override_arrival.or_else(|| {
        parsed
            .area
            .arrival()
            .and_then(|path| path.points.first())
            .map(|path| path.position)
    });
    if let Some(p) = point
        && let Ok(zones) = room_zones_from(parsed)
        && let Some(idx) = zone_at(&zones, p.map(|v| v * GR2_TO_METRES))
    {
        return Ok(zones[idx].lighting.clone());
    }
    Ok(Lighting::of(&profiles[0]))
}

pub fn of_area(install: &Install, area_id: &str, named: Option<&str>) -> Result<Lighting, String> {
    let parsed = crate::areas::ParsedArea::read(install, area_id)?;
    of_area_from(&parsed, named, None)
}

/// The box most of a room's placed positions fall in, in the area's own
/// space. It is the room's rough extent rather than its walls.
///
/// Three things keep the box to the room itself:
///
/// - An instance's position is relative to its parent, so each one is carried
///   up its parent chain first.
/// - An instance placed at exactly the origin is left out. A room's shell
///   models stand there, with their vertices already in the area's space.
///   Counting them stretched every room's box to reach the origin, and on the
///   Jedi Knight's ship a camera on the main stairs was judged to be in the
///   captain's quarters.
/// - The box spans the middle 90% of the positions on each axis. A room can
///   place a few things far away, such as the commons' one placement 141 m
///   out, and one of them would otherwise make the room larger than the rooms
///   around it.
fn props_box(instances: &[area::Instance]) -> Option<([f32; 3], [f32; 3])> {
    let objects: std::collections::HashMap<u64, &area::Instance> =
        instances.iter().map(|inst| (inst.id, inst)).collect();
    let positions: Vec<[f32; 3]> = instances
        .iter()
        .filter(|inst| inst.position().is_some())
        .filter_map(|inst| {
            crate::spawners::world_transform(&objects, inst.id).map(|(at, _)| [at.x, at.y, at.z])
        })
        .filter(|at| *at != [0.0; 3] && at.iter().all(|v| v.is_finite()))
        .collect();
    if positions.is_empty() {
        return None;
    }
    if positions.len() < 4 {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for p in &positions {
            for axis in 0..3 {
                min[axis] = min[axis].min(p[axis]);
                max[axis] = max[axis].max(p[axis]);
            }
        }
        return Some((min, max));
    }
    // Reject stray far-away outlier props (e.g. a few misplaced instances
    // hundreds of metres away from a cave) using a per-axis Tukey fence around
    // the interquartile range, while preserving 100% of compact rooms without
    // trimming their walls or doorways.
    let mut fence_lo = [0.0f32; 3];
    let mut fence_hi = [0.0f32; 3];
    let mut values: Vec<f32> = Vec::with_capacity(positions.len());
    for axis in 0..3 {
        values.clear();
        values.extend(positions.iter().map(|p| p[axis]));
        let last = values.len() - 1;
        let q1_idx = (last as f32 * 0.25).round() as usize;
        let q3_idx = (last as f32 * 0.75).round() as usize;
        let (_, &mut q1, right) = values.select_nth_unstable_by(q1_idx, f32::total_cmp);
        let q3 = if q3_idx == q1_idx {
            q1
        } else {
            *right
                .select_nth_unstable_by(q3_idx - q1_idx - 1, f32::total_cmp)
                .1
        };
        // Minimum 1.0 game unit (= 10 m) span prevents flat floors/ceilings
        // from collapsing the vertical fence to zero.
        let margin = (q3 - q1).max(1.0) * 1.5;
        fence_lo[axis] = q1 - margin;
        fence_hi[axis] = q3 + margin;
    }
    let inliers: Vec<[f32; 3]> = positions
        .iter()
        .copied()
        .filter(|p| (0..3).all(|a| p[a] >= fence_lo[a] && p[a] <= fence_hi[a]))
        .collect();
    let pts = if inliers.is_empty() {
        &positions
    } else {
        &inliers
    };
    let mut min = [0.0f32; 3];
    let mut max = [0.0f32; 3];
    for axis in 0..3 {
        values.clear();
        values.extend(pts.iter().map(|p| p[axis]));
        let last = values.len() - 1;
        let low = (last as f32 * 0.05).round() as usize;
        let high = (last as f32 * 0.95).round() as usize;
        let (_, &mut lo_val, right) = values.select_nth_unstable_by(low, f32::total_cmp);
        min[axis] = lo_val;
        max[axis] = if high == low {
            lo_val
        } else {
            *right
                .select_nth_unstable_by(high - low - 1, f32::total_cmp)
                .1
        };
    }
    Some((min, max))
}

/// How far a point is from a box, zero when it is inside.
fn distance_to(point: [f32; 3], (min, max): ([f32; 3], [f32; 3])) -> f32 {
    let mut sum = 0.0;
    for axis in 0..3 {
        let outside = (min[axis] - point[axis])
            .max(point[axis] - max[axis])
            .max(0.0);
        sum += outside * outside;
    }
    sum.sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Area profile of the Jedi Knight's ship, as its `area.dat` writes
    /// it.
    const SHIP: &str = "~0|34|23|diffuse_bloom_intensity|1|0|15|static_fog_ramp|2|30|18|static_light_front|8|#1,1,1,1|14|static_fog_max|1|0|20|static_clip_extended|3|100|17|static_light_side|14|#0.5,0.5,0.5,1|17|static_fog_colors|8|#1,1,1,1|13|skyscene_room|8|skyscene|16|static_fog_start|2|10|21|specular_bloom_cutoff|4|0.75|15|bloom_intensity|1|1|19|skybox_bloom_cutoff|3|0.5|11|light_polar|3|180|20|static_clip_distance|3|100|14|static_fog_min|1|0|16|illumination_map|46|/art/lights/spc_exterior_lightramp_imp_foundry|17|skyspec_intensity|1|4|24|emissive_bloom_intensity|1|1|18|rimlight_intensity|1|2|22|skybox_bloom_intensity|1|1|20|static_fog_color_sky|8|#1,1,1,1|13|light_azimuth|1|0|24|specular_bloom_intensity|1|1|15|environment_map|0||21|static_fog_colors_end|2|20|20|diffuse_bloom_cutoff|1|1|24|cast_directional_shadows|5|false|22|static_light_intensity|1|1|17|static_light_back|8|#0,0,0,1|11|modified_by|1|0|18|static_light_model|8|textured|23|static_fog_colors_start|1|5|10|is_outdoor|5|false|8|timeline|1|0|";

    #[test]
    fn a_profile_reads_its_keys_and_values() {
        let profile = Profile::read("Area", SHIP).unwrap();
        assert_eq!(profile.text("static_light_model"), Some("textured"));
        assert_eq!(
            profile.text("illumination_map"),
            Some("/art/lights/spc_exterior_lightramp_imp_foundry")
        );
        assert_eq!(profile.number("light_polar"), Some(180.0));
        assert_eq!(profile.number("light_azimuth"), Some(0.0));
        assert_eq!(profile.number("rimlight_intensity"), Some(2.0));
        assert_eq!(profile.flag("cast_directional_shadows"), Some(false));
        assert_eq!(profile.flag("is_outdoor"), Some(false));
        assert_eq!(profile.colour("static_light_front"), Some([1.0, 1.0, 1.0]));
        assert_eq!(profile.colour("static_light_side"), Some([0.5, 0.5, 0.5]));
        assert_eq!(profile.colour("static_light_back"), Some([0.0, 0.0, 0.0]));
        // An empty value is a key with nothing after it, not a missing key.
        assert_eq!(profile.text("environment_map"), Some(""));
    }

    #[test]
    fn a_rooms_effects_have_their_place_and_their_settings() {
        use fmt_swtor::area::{Area, Instance, PARENT, POSITION, Prop, SCALE};
        let word = |v: f32| Prop::Word(v.to_le_bytes());
        let effect = |id, more: Vec<(u32, Prop)>| Instance {
            id,
            asset: 1,
            props: [(FX_PLACEABLE_SPEC, Prop::Str("fire".into()))]
                .into_iter()
                .chain(more)
                .collect(),
        };
        let parent = Instance {
            id: 9,
            asset: 2,
            props: vec![
                (POSITION, Prop::Vec3([1.0, 0.0, 0.0])),
                (SCALE, Prop::Vec3([2.0; 3])),
            ],
        };
        let area = crate::areas::ParsedArea {
            area_id: String::new(),
            area_bytes: vec![],
            area: Area {
                rooms: vec!["Hall".into()],
                assets: vec![(1, FX_PLACEABLE_ASSET.into()), (2, "box.gr2".into())],
                paths: vec![],
                name: String::new(),
                id: 0,
            },
            rooms: vec![(
                "Hall".into(),
                Some(Ok(vec![
                    parent,
                    effect(
                        1,
                        vec![
                            (PARENT, Prop::Long(9)),
                            (POSITION, Prop::Vec3([0.5, 0.0, 0.0])),
                            (FX_AGAIN, Prop::Str("0.1".into())),
                            (FX_AGAIN_RANDOM, word(3.0)),
                            (FX_SPREAD, Prop::Vec3([0.5, 0.0, 0.0])),
                            (FX_MIN_DISTANCE, word(0.4)),
                            (FX_MAX_DISTANCE, word(15.0)),
                        ],
                    ),
                    effect(2, vec![]),
                    effect(3, vec![(FX_PAUSED, Prop::Bool(true))]),
                ])),
            )],
            room_schemes: vec![None],
        };
        let found = room_effects_from(&area);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].room, "hall");
        assert_eq!(found[0].effect.position, [20.0, 0.0, 0.0]);
        assert_eq!(found[0].effect.scale, [2.0; 3]);
        assert_eq!(
            found[0].rules,
            EffectRules {
                again_s: 0.1,
                again_random_s: 3.0,
                spread: [5.0, 0.0, 0.0],
                min_m: 4.0,
                max_m: Some(150.0),
                ..Default::default()
            }
        );
        assert_eq!(found[1].rules, EffectRules::default());
        // The plain list is the same places, and does not ask what is on.
        assert_eq!(placed_effects_from(&area, "hall").len(), 3);
    }

    #[test]
    fn a_blob_without_its_marker_is_not_a_profile() {
        assert!(Profile::read("Area", "static_light_front=#1,1,1,1").is_none());
        assert!(Profile::read("Area", "~0|0|").is_none());
    }

    #[test]
    fn the_settings_text_yields_one_profile_per_room() {
        let bytes = area_bytes(&[
            "cine_space",
            "~0|2|12|light_polar|7|147.381|18|static_light_front|8|#1,1,1,1|",
            "spc_ps_jedi_int_blue",
            "~0|3|18|static_light_model|11|three_point|13|light_azimuth|7|86.6335|15|environment_map|60|/art/environmentMaps/spc_ps_jedi_knight/spc_ps_jedi_int_blue|",
        ]);
        let profiles = profiles_of(&bytes).unwrap();
        assert_eq!(profiles.len(), 2, "{profiles:?}");
        assert_eq!(profiles[0].name, "cine_space");
        assert_eq!(profiles[0].number("light_polar"), Some(147.381));
        assert_eq!(profiles[1].name, "spc_ps_jedi_int_blue");
        assert_eq!(profiles[1].text("static_light_model"), Some("three_point"));
        assert_eq!(
            Lighting::of(&profiles[1]).environment_map.as_deref(),
            Some("/art/environmentMaps/spc_ps_jedi_knight/spc_ps_jedi_int_blue")
        );
    }

    #[test]
    fn a_rooms_lighting_is_its_own_colours_and_angles() {
        let profile = Profile::read("Area", SHIP).unwrap();
        let lighting = Lighting::of(&profile);
        assert_eq!(lighting.profile, "Area");
        assert_eq!(lighting.model, "textured");
        assert!(!lighting.three_point());
        assert_eq!(lighting.intensity, 1.0);
        assert!(!lighting.shadows, "the ship's profile casts none");
        assert!(!lighting.outdoor);
        // A polar past 90 is a light below the horizon: no sun in the room.
        assert!(lighting.toward()[2] < -0.99, "{:?}", lighting.toward());
        assert!(lighting.illumination_map.is_some());
        assert!(lighting.environment_map.is_none(), "an empty path is none");
    }

    #[test]
    fn only_a_textured_room_takes_the_ramp_it_names() {
        let of = |model: &str| {
            let blob = format!(
                "~0|4|18|static_light_model|{}|{model}|16|illumination_map|17|/art/lights/a_red|20|static_light_ambient|14|#0.1,0.2,0.3,1|20|static_light_diffuse|14|#0.5,0.5,0.5,1|",
                model.len()
            );
            Lighting::of(&Profile::read("Area", &blob).unwrap())
        };
        assert!(of("textured").takes_ramp());
        let three = of("three_point");
        assert!(!three.takes_ramp() && three.illumination_map.is_some());
        assert_eq!((three.front, three.side), ([1.0; 3], [0.5; 3]));
        let ambient = of("ambient_diffuse");
        assert!(!ambient.takes_ramp());
        assert_eq!(ambient.side, [0.1, 0.2, 0.3]);
        assert_eq!(ambient.back, ambient.side);
        assert!((ambient.front[2] - 0.8).abs() < 1e-6);
    }

    #[test]
    fn a_three_point_room_points_its_key_from_its_angles() {
        let mut lighting = Lighting::of(&Profile::read("Area", SHIP).unwrap());
        lighting.model = "three_point".into();
        lighting.azimuth = 0.0;
        lighting.polar = 0.0;
        assert_eq!(lighting.toward(), [0.0, 0.0, 1.0], "straight above");
        lighting.polar = 90.0;
        lighting.azimuth = 90.0;
        let toward = lighting.toward();
        assert!(toward[0].abs() < 1e-6, "{toward:?}");
        assert!((toward[1] - 1.0).abs() < 1e-6, "{toward:?}");
        assert!(toward[2].abs() < 1e-6, "{toward:?}");
    }

    /// The real `area.dat` of the Jedi Knight's ship, when the install is
    /// there: the text above is one profile, and this checks the reader
    /// against the file it was copied from.
    #[test]
    fn the_ships_rooms_carry_the_light_the_game_draws() -> Result<(), String> {
        let Some(root) = Install::find() else {
            return Ok(());
        };
        let install = Install::open(&root).map_err(|error| error.to_string())?;
        let id = "4611686051284476033";
        let lighting = of_area(&install, id, None)?;
        assert!(!lighting.profile.is_empty(), "{lighting:?}");
        assert!(lighting.intensity > 0.0, "{lighting:?}");
        // Every profile on the ship lights with white in front and grey to
        // the side, and a back light that is off.
        assert!(
            lighting.front.iter().all(|channel| *channel > 0.9),
            "{lighting:?}"
        );
        assert!(
            lighting.side.iter().all(|channel| *channel >= 0.4),
            "{lighting:?}"
        );
        assert!(
            lighting.back.iter().all(|channel| *channel < 0.1),
            "{lighting:?}"
        );
        // A named room wins over the arrival's, and the cockpit is the one
        // profile the ship gives an environment map.
        let cockpit = of_area(&install, id, Some("spc_ps_jedi_int_cockpit"))?;
        assert_eq!(cockpit.profile, "spc_ps_jedi_int_cockpit");
        assert!(cockpit.environment_map.is_some(), "{cockpit:?}");
        Ok(())
    }

    /// A fake install: files by path, the way the materials tests read one
    /// without the game being there.
    struct Map(std::collections::HashMap<String, Vec<u8>>);

    impl Map {
        fn new() -> Map {
            Map(Default::default())
        }
        fn file(mut self, path: &str, bytes: Vec<u8>) -> Self {
            self.0.insert(path.to_string(), bytes);
            self
        }
    }

    impl Files for Map {
        fn read(&self, path: &str) -> Option<Result<Vec<u8>, String>> {
            self.0.get(path).map(|bytes| Ok(bytes.clone()))
        }
    }

    /// An uncompressed 32-bit `.dds` of the given pixels, stored the way the
    /// format stores them, with `faces` faces and `mips` levels a face.
    fn dds(width: u32, height: u32, pixels: &[[u8; 4]], faces: u32, mips: u32) -> Vec<u8> {
        let mut out = vec![0u8; 128];
        out[0..4].copy_from_slice(b"DDS ");
        out[4..8].copy_from_slice(&124u32.to_le_bytes());
        out[12..16].copy_from_slice(&height.to_le_bytes());
        out[16..20].copy_from_slice(&width.to_le_bytes());
        out[28..32].copy_from_slice(&mips.to_le_bytes());
        out[76..80].copy_from_slice(&32u32.to_le_bytes());
        out[88..92].copy_from_slice(&32u32.to_le_bytes());
        for (index, mask) in [0x00ff_0000u32, 0x0000_ff00, 0x0000_00ff, 0xff00_0000]
            .iter()
            .enumerate()
        {
            out[92 + index * 4..96 + index * 4].copy_from_slice(&mask.to_le_bytes());
        }
        out[112..116].copy_from_slice(&(if faces == 6 { 0xfe00u32 } else { 0 }).to_le_bytes());
        // Stored BGRA, its channels taken from the header's masks.
        for pixel in pixels {
            out.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
        out
    }

    #[test]
    fn a_lamp_reads_its_colour_strength_and_ramp() {
        let instance = area::Instance {
            id: 1,
            asset: 2,
            props: vec![
                (area::POSITION, area::Prop::Vec3([10.0, 20.0, 30.0])),
                (area::SCALE, area::Prop::Vec3([0.5, 0.8, 0.4])),
                (LAMP_COLOUR, area::Prop::Vec4([0.18, 0.66, 0.82, 1.0])),
                (LAMP_INTENSITY, area::Prop::Str("1.5".into())),
                (
                    LAMP_PROFILE,
                    area::Prop::Str("art/lights/fill_235_210_207".into()),
                ),
                (
                    LAMP_FALLOFF,
                    area::Prop::Str("art/lights/falloff_exponential".into()),
                ),
            ],
        };
        let lamp = Lamp::of("commons", LIGHT_ASSET, &instance).unwrap();
        assert_eq!(lamp.room, "commons");
        assert_eq!(lamp.position, [100.0, 200.0, 300.0], "a game unit is 10 m");
        assert!(
            (lamp.range - 8.0).abs() < 1e-5,
            "scale 0.8 -> 8 m: {}",
            lamp.range
        );
        assert_eq!(lamp.colour, [0.18, 0.66, 0.82]);
        assert_eq!(lamp.intensity, 1.5);
        assert_eq!(
            lamp.rotation, [0.0; 3],
            "a lamp that stores no turn has none"
        );
        assert_eq!(lamp.profile.as_deref(), Some("art/lights/fill_235_210_207"));
        assert_eq!(
            lamp.falloff.as_deref(),
            Some("art/lights/falloff_exponential")
        );
        assert!(lamp.lens.is_none());
        // A model instance is not a light, whatever it is called.
        assert!(Lamp::of("commons", r"\art\x.gr2", &instance).is_none());
        // An instance that names no colour is a white light at full
        // strength.
        let bare = area::Instance {
            id: 3,
            asset: 4,
            props: vec![(area::POSITION, area::Prop::Vec3([0.0; 3]))],
        };
        let lamp = Lamp::of("commons", LIGHT_ASSET, &bare).unwrap();
        assert_eq!(lamp.colour, [1.0; 3]);
        assert_eq!(lamp.intensity, 1.0);
    }

    #[test]
    fn a_lamps_range_is_its_last_stored_value() {
        // The hall of the Jedi Temple stores its lamps this way.
        let mut instance = area::Instance {
            id: 1,
            asset: 2,
            props: vec![
                (area::POSITION, area::Prop::Vec3([0.0; 3])),
                (area::SCALE, area::Prop::Vec3([2.0, 3.0, 4.0])),
                (LAMP_RANGE, area::Prop::Word(0.0_f32.to_le_bytes())),
                (LAMP_RANGE, area::Prop::Str(".6".into())),
            ],
        };
        let lamp = Lamp::of("hall", LIGHT_ASSET, &instance).unwrap();
        assert_eq!(lamp.range_factor, 0.6);
        assert!((lamp.range - 24.0).abs() < 1e-3, "{}", lamp.range);
        // The number alone names no range.
        instance.props.pop();
        let lamp = Lamp::of("hall", LIGHT_ASSET, &instance).unwrap();
        assert_eq!((lamp.range_factor, lamp.range), (1.0, 40.0));
    }

    #[test]
    fn a_lamps_shadow_angle_takes_in_its_range() {
        use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};
        let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
        // The tangent of the angle is multiplied by the range.
        let angle = lamp_shadow_angle(FRAC_PI_4, Some(1.5));
        assert!((angle.tan() - 1.5).abs() < 1e-5);
        assert!(near(lamp_shadow_angle(0.6, None), 0.6));
        // An angle of 0 or less counts as 45 degrees, and 90 is the most.
        assert!(near(lamp_shadow_angle(0.0, Some(2.0)), 2f32.atan()));
        assert!(near(lamp_shadow_angle(-1.0, None), FRAC_PI_4));
        assert_eq!(lamp_shadow_angle(3.0, Some(0.5)), FRAC_PI_2);
    }

    #[test]
    fn a_ramp_runs_from_its_darkest_end_to_its_brightest() {
        let files = Map::new().file(
            "/resources/art/lights/x_ramp.dds",
            dds(
                3,
                1,
                &[[0, 0, 0, 255], [128, 64, 32, 255], [255, 255, 255, 255]],
                1,
                1,
            ),
        );
        let ramp = ramp(&files, r"art\lights\x_ramp").unwrap();
        assert_eq!(ramp.len(), 3);
        assert_eq!(ramp[0], [0.0, 0.0, 0.0]);
        assert!((ramp[1][0] - 128.0 / 255.0).abs() < 1e-6, "{:?}", ramp[1]);
        assert_eq!(ramp[2], [1.0, 1.0, 1.0]);
        assert_eq!(
            art_texture("art/lights/x_ramp.dds"),
            "/resources/art/lights/x_ramp.dds"
        );
    }

    #[test]
    fn a_cubemap_gives_its_six_faces_in_order() {
        let mut pixels = Vec::new();
        for face in 0..6u8 {
            for _ in 0..4 {
                pixels.push([face * 10, 0, 0, 255]);
            }
        }
        let files = Map::new().file("/resources/art/env.dds", dds(2, 2, &pixels, 6, 1));
        let (size, data) = environment_faces(&files, "art/env").unwrap();
        assert_eq!(size, 2);
        assert_eq!(data.len(), 6 * 2 * 2 * 4);
        for face in 0..6usize {
            assert_eq!(data[face * 16], face as u8 * 10, "face {face} is its own");
        }
        assert_eq!(environment_levels(size, &data), 1);
        // A plain image is not a cubemap.
        let plain = Map::new().file("/resources/art/plain.dds", dds(2, 2, &pixels[..4], 1, 1));
        assert!(environment_faces(&plain, "art/plain").is_err());
    }

    #[test]
    fn a_cubemap_keeps_the_levels_its_file_stores() {
        // Each face stores its four texels and then a single darker one.
        let mut pixels = Vec::new();
        for face in 0..6u8 {
            pixels.extend([[100 + face, 0, 0, 255]; 4]);
            pixels.push([10 + face, 0, 0, 255]);
        }
        let files = Map::new().file("/resources/art/env.dds", dds(2, 2, &pixels, 6, 2));
        let (size, data) = environment_faces(&files, "art/env").unwrap();
        assert_eq!((size, data.len()), (2, 6 * 5 * 4));
        assert_eq!(environment_levels(size, &data), 2);
        for face in 0..6usize {
            let own = &data[face * 20..][..20];
            assert_eq!((own[0], own[16]), (100 + face as u8, 10 + face as u8));
        }
        assert_eq!(environment_levels(256, &[0; 6 * 256 * 256 * 4]), 1);
    }

    /// The ship's real lamps, ramp and environment map, when the install is
    /// there: the counts are the ones `tor lamps` reports.
    #[test]
    fn the_ship_places_lamps_and_names_a_ramp_and_a_cubemap() -> Result<(), String> {
        let Some(root) = Install::find() else {
            return Ok(());
        };
        let install = Install::open(&root).map_err(|error| error.to_string())?;
        let id = "4611686051284476033";
        let lamps = lamps(&install, id)?;
        assert_eq!(lamps.len(), 121, "the ship places 121 lights");
        let rooms: std::collections::BTreeSet<&str> =
            lamps.iter().map(|lamp| lamp.room.as_str()).collect();
        assert_eq!(rooms.len(), 11);
        assert!(
            lamps.iter().all(|lamp| lamp.intensity > 0.5),
            "every lamp has a strength"
        );
        assert!(
            lamps
                .iter()
                .all(|lamp| lamp.profile.as_deref() == Some("art/lights/fill_235_210_207")),
            "the ship's lamps share one ramp"
        );

        let lighting = of_area(&install, id, None)?;
        let ramp = ramp(&install, lighting.illumination_map.as_deref().unwrap())?;
        assert_eq!(ramp.len(), 32, "a ramp is 32 texels long");
        assert!(ramp.iter().all(|colour| colour.iter().all(|c| *c <= 1.0)));

        let name = lighting.environment_map.as_deref().unwrap();
        let (size, faces) = environment_faces(&install, name)?;
        assert_eq!(size, 256, "the ship's cubemap is 256 texels a side");
        // Its nine levels go down to a single texel.
        assert_eq!(environment_levels(size, &faces), 9);
        let face = faces.len() / 6;
        assert_eq!(face, 4 * 87_381, "six faces with their levels, packed");
        // The six faces really are different images.
        let first = &faces[..face];
        let second = &faces[face..2 * face];
        assert_ne!(first, second, "two faces of a cubemap are not the same");
        Ok(())
    }

    #[test]
    fn a_room_with_no_profile_of_its_own_takes_the_nearest_unclaimed_one() {
        let names = [
            "Area",
            "spc_ps_jedi_ext",
            "spc_ps_jedi_int_blue",
            "spc_ps_jedi_int_cockpit",
        ];
        let profiles: Vec<Profile> = names
            .iter()
            .map(|name| Profile::read(name, SHIP).unwrap())
            .collect();
        let rooms: Vec<String> = [
            "_everywhere_",
            "spc_ps_jedi_int_cockpit",
            "spc_ps_jedi_int_commons",
            "spc_ps_jedi_int_lounge",
            "spc_ps_jedi_ext",
            "Default",
        ]
        .iter()
        .map(|room| room.to_string())
        .collect();
        let mapped = rooms_to_profiles(&profiles, &rooms);
        let by_room = |room: &str| {
            let at = rooms.iter().position(|r| r == room).unwrap();
            mapped[at].map(|slot| profiles[slot].name.as_str())
        };
        // A room named like a profile takes that one, not the interior it also
        // shares a start with.
        assert_eq!(
            by_room("spc_ps_jedi_int_cockpit"),
            Some("spc_ps_jedi_int_cockpit")
        );
        assert_eq!(by_room("spc_ps_jedi_ext"), Some("spc_ps_jedi_ext"));
        // The other interior rooms take the interior profile.
        assert_eq!(
            by_room("spc_ps_jedi_int_commons"),
            Some("spc_ps_jedi_int_blue")
        );
        assert_eq!(
            by_room("spc_ps_jedi_int_lounge"),
            Some("spc_ps_jedi_int_blue")
        );
        // A name that shares nothing with an unclaimed profile takes none, and
        // the caller's fallback stands.
        assert_eq!(by_room("_everywhere_"), None);
        assert_eq!(by_room("Default"), None);
    }

    #[test]
    fn explicit_room_schemes_override_name_prefix_matching() {
        let names = [
            "Area",
            "cine_dantooine",
            "quarter_corp",
            "quarter_crafting",
            "quarter_mall",
            "quarter_market",
            "rep_ship_interior",
        ];
        let profiles: Vec<Profile> = names
            .iter()
            .map(|name| Profile::read(name, SHIP).unwrap())
            .collect();
        let rooms: Vec<String> = [
            "station_center",
            "station_northeast_quadrant",
            "station_northwest_quadrant",
            "station_southeast_quadrant",
            "station_southwest_quadrant",
            "station_hangar_knight",
        ]
        .iter()
        .map(|room| room.to_string())
        .collect();
        let schemes: Vec<Option<String>> = [
            Some("quarter_corp"),
            Some("quarter_market"),
            Some("quarter_crafting"),
            Some("quarter_mall"),
            Some("quarter_corp"),
            Some("rep_ship_interior"),
        ]
        .iter()
        .map(|s| s.map(str::to_string))
        .collect();
        let mapped = rooms_to_profiles_with_schemes(&profiles, &rooms, &schemes);
        let by_room = |room: &str| {
            let at = rooms.iter().position(|r| r == room).unwrap();
            mapped[at].map(|slot| profiles[slot].name.as_str())
        };
        assert_eq!(by_room("station_center"), Some("quarter_corp"));
        assert_eq!(
            by_room("station_northeast_quadrant"),
            Some("quarter_market")
        );
        assert_eq!(
            by_room("station_northwest_quadrant"),
            Some("quarter_crafting")
        );
        assert_eq!(by_room("station_southeast_quadrant"), Some("quarter_mall"));
        assert_eq!(by_room("station_southwest_quadrant"), Some("quarter_corp"));
        assert_eq!(by_room("station_hangar_knight"), Some("rep_ship_interior"));
    }

    #[test]
    fn indoor_two_stop_fog_blends_toward_near_colour() {
        let blob =
            "~0|2|10|is_outdoor|5|false|17|static_fog_colors|29|#0.2,0.2,0.2,1|#1.0,0.6,0.2,1|";
        let profile = Profile::read("quarter_crafting", blob).unwrap();
        let lighting = Lighting::of(&profile);
        assert!(
            (lighting.fog_colour[0] - 0.4).abs() < 1e-5,
            "{:?}",
            lighting.fog_colour
        );
        assert!(
            (lighting.fog_colour[1] - 0.3).abs() < 1e-5,
            "{:?}",
            lighting.fog_colour
        );
        assert!(
            (lighting.fog_colour[2] - 0.2).abs() < 1e-5,
            "{:?}",
            lighting.fog_colour
        );
    }

    #[test]
    fn republic_fleet_rooms_use_their_room_dat_schemes_not_cine_dantooine() -> Result<(), String> {
        let Some(root) = Install::find() else {
            return Ok(());
        };
        let install = Install::open(&root).map_err(|error| error.to_string())?;
        let id = "4611686198204660000";
        let Ok(parsed) = crate::areas::ParsedArea::read(&install, id) else {
            return Ok(());
        };
        let zones = room_zones_from(&parsed)?;
        let zone_profile = |room: &str| {
            zones
                .iter()
                .find(|z| z.room.eq_ignore_ascii_case(room))
                .map(|z| z.lighting.profile.as_str())
        };
        assert_eq!(zone_profile("station_center"), Some("quarter_corp"));
        assert_eq!(
            zone_profile("station_northeast_quadrant"),
            Some("quarter_market")
        );
        assert_eq!(
            zone_profile("station_northwest_quadrant"),
            Some("quarter_crafting")
        );
        assert_eq!(
            zone_profile("station_southeast_quadrant"),
            Some("quarter_mall")
        );
        assert_eq!(
            zone_profile("station_southwest_quadrant"),
            Some("quarter_corp")
        );
        assert!(
            !zones
                .iter()
                .any(|z| z.room.eq_ignore_ascii_case("cine_dantooine")),
            "cutscene soundstage profile must not become an area-wide fallback zone"
        );
        let arrival = of_area_from(&parsed, None, None)?;
        assert_eq!(arrival.profile, "quarter_corp");
        assert!(!arrival.outdoor);
        Ok(())
    }

    #[test]
    fn a_room_is_found_by_name_and_a_point_by_its_box() {
        let profiles = [
            Profile::read("cine_space", SHIP).unwrap(),
            Profile::read("skyscene", SHIP).unwrap(),
        ];
        assert_eq!(named(&profiles, "SkyScene").unwrap().name, "skyscene");
        assert!(named(&profiles, "nowhere").is_none());
        let bounds = ([-10.0, -10.0, 0.0], [10.0, 10.0, 4.0]);
        assert_eq!(distance_to([0.0, 0.0, 1.0], bounds), 0.0);
        assert_eq!(distance_to([13.0, 0.0, 1.0], bounds), 3.0);
        assert!((distance_to([13.0, 14.0, 1.0], bounds) - 5.0).abs() < 1e-5);

        // Nested zones prefer the smaller enclosed room over an outer hull.
        let mut lighting = Lighting::of(&profiles[0]);
        let outside = RoomZone {
            room: "outer".into(),
            min: [-50.0, -50.0, -50.0],
            max: [50.0, 50.0, 50.0],
            lighting: lighting.clone(),
        };
        let inner = RoomZone {
            room: "inner".into(),
            min: [-5.0, -5.0, -5.0],
            max: [5.0, 5.0, 5.0],
            lighting: lighting.clone(),
        };
        let zones = [outside, inner];
        assert_eq!(zone_at(&zones, [0.0, 0.0, 0.0]), Some(1));
        assert_eq!(zone_at(&zones, [20.0, 0.0, 0.0]), Some(0));

        // A ship's exterior boxes the whole hull, so it is as near as the room
        // the player stands in; the indoor room wins that tie even though the
        // exterior's box is smaller.
        lighting.outdoor = true;
        let shell = RoomZone {
            room: "spc_ps_jedi_ext".into(),
            min: [-3.0, 0.0, -71.0],
            max: [3.6, 43.0, 0.0],
            lighting: lighting.clone(),
        };
        lighting.outdoor = false;
        let deck = RoomZone {
            room: "spc_ps_jedi_int_commons".into(),
            min: [-15.0, 0.0, -40.0],
            max: [15.5, 20.0, 2.9],
            lighting,
        };
        let ship = [shell, deck];
        assert_eq!(zone_at(&ship, [0.0, 8.6, -28.6]), Some(1));
    }

    #[test]
    fn sticky_room_choice_needs_a_clear_step_into_the_next_room() {
        let lighting = Lighting::of(&Profile::read("room", SHIP).unwrap());
        // Two indoor rooms side by side along x, with a 2 m doorway gap.
        let a = RoomZone {
            room: "a".into(),
            min: [-10.0, 0.0, -5.0],
            max: [-1.0, 4.0, 5.0],
            lighting: lighting.clone(),
        };
        let b = RoomZone {
            room: "b".into(),
            min: [1.0, 0.0, -5.0],
            max: [10.0, 4.0, 5.0],
            lighting,
        };
        let zones = [a, b];
        let at = |x: f32, cur| zone_at_sticky(zones.iter(), [x, 2.0, 0.0], cur);
        // With no current room, the nearest room wins.
        assert_eq!(at(0.9, None), Some(1));
        // From room a, the doorway and the first 0.5 m of room b stay a.
        assert_eq!(at(0.9, Some(0)), Some(0));
        assert_eq!(at(1.3, Some(0)), Some(0));
        // At 0.5 m inside room b, the room changes.
        assert_eq!(at(1.5, Some(0)), Some(1));
        // Stepping back into the doorway keeps room b.
        assert_eq!(at(-0.9, Some(1)), Some(1));
        assert_eq!(at(-1.6, Some(1)), Some(0));
    }

    /// An `area.dat` with the given strings in section 3 and nothing else a
    /// lighting read needs: no rooms, no assets, no paths.
    fn area_bytes(settings: &[&str]) -> Vec<u8> {
        fn string(out: &mut Vec<u8>, text: &str) {
            out.extend((text.len() as u32 + 1).to_le_bytes());
            out.extend(text.as_bytes());
            out.push(0);
        }
        let mut file = vec![];
        string(&mut file, area::AREA_SIGNATURE);
        let offsets_at = file.len();
        file.extend([0u8; 36]);
        let mut offsets = [0u32; 9];
        // Sections 0 to 2 hold a count and nothing else, so each is one
        // empty table.
        for offset in offsets.iter_mut().take(3) {
            *offset = file.len() as u32;
            file.extend(0u32.to_le_bytes());
        }
        offsets[3] = file.len() as u32;
        for text in settings {
            file.extend(text.as_bytes());
            file.push(0);
        }
        for offset in offsets.iter_mut().take(8).skip(4) {
            *offset = file.len() as u32;
        }
        offsets[8] = file.len() as u32;
        file.extend(1u64.to_le_bytes());
        string(&mut file, "test_area");
        for (index, offset) in offsets.iter().enumerate() {
            file[offsets_at + index * 4..offsets_at + index * 4 + 4]
                .copy_from_slice(&offset.to_le_bytes());
        }
        file
    }

    #[test]
    fn tython_outdoor_spawns_resolve_to_outdoor_area_profile() -> Result<(), String> {
        let Some(root) = Install::find() else {
            return Ok(());
        };
        let install = Install::open(&root).map_err(|error| error.to_string())?;
        let Ok(parsed) = crate::areas::ParsedArea::read(&install, "4611686019869492753") else {
            return Ok(());
        };
        let zones = room_zones_from(&parsed)?;
        let arrival = of_area_from(&parsed, None, None)?;
        assert_eq!(arrival.profile, "Area");
        assert!(arrival.outdoor);
        assert!(arrival.shadows);
        for (name, pt) in [
            ("gnarls_spawn", [-597.0, -69.0, -1261.0]),
            ("temple_taxi", [-135.0, -80.0, -451.0]),
        ] {
            let idx = zone_at(&zones, pt).ok_or_else(|| format!("no zone at {name}"))?;
            assert_eq!(
                zones[idx].lighting.profile, "Area",
                "expected outdoor Area profile at {name}, got {} ({})",
                zones[idx].room, zones[idx].lighting.profile
            );
            assert!(zones[idx].lighting.outdoor);
            assert!(zones[idx].lighting.shadows);
        }
        let retreat_idx =
            zone_at(&zones, [-587.6, -69.1, -1336.3]).ok_or("no zone at gnarls_retreat_int_a")?;
        assert_eq!(zones[retreat_idx].room, "gnarls_retreat_int_a");
        assert_eq!(zones[retreat_idx].lighting.profile, "Area");
        let retreat_lamps: Vec<_> = lamps_from(&parsed)
            .into_iter()
            .filter(|l| l.room.eq_ignore_ascii_case("gnarls_retreat_int_a"))
            .collect();
        assert!(
            !retreat_lamps.is_empty(),
            "gnarls_retreat_int_a should have placed lamps"
        );
        assert!(
            retreat_lamps
                .iter()
                .any(|l| l.light_type == LightType::Omni),
            "gnarls_retreat_int_a lamps should decode Prop::Group(2) as LightType::Omni"
        );
        Ok(())
    }

    #[test]
    fn cloud_scroll_wraps_at_sixteen_tiles() {
        let s = ScrollingLight {
            enabled: true,
            tile_rate: 2.0,
            u_speed: 1.0,
            v_speed: -1.0,
            mask_tile_rate: 1.0,
            mask_u_speed: 0.0,
            mask_v_speed: 0.0,
            ..ScrollingLight::default()
        };
        let mut c = CloudScroll::default();
        c.advance(&s, 31.0, 0.0);
        assert!((c.offset[0] - 31.0).abs() < 1e-5);
        c.advance(&s, 33.0, 2.0);
        // 33 passes 16 * 2 = 32, so it jumps back by 64.
        assert!((c.offset[0] + 31.0).abs() < 1e-5);
        assert!((c.offset[1] - 31.0).abs() < 1e-5);
    }

    #[test]
    fn cloud_scroll_keeps_its_speed_and_does_not_drift() {
        let s = ScrollingLight {
            enabled: true,
            tile_rate: 20.0,
            u_speed: 0.5,
            v_speed: -0.25,
            mask_tile_rate: 40.0,
            mask_u_speed: 0.1,
            mask_v_speed: 0.2,
            ..ScrollingLight::default()
        };
        let mut c = CloudScroll::default();
        let (start, dt) = (100.0, 1.0 / 45.0);
        c.advance(&s, start, 0.0);
        assert_eq!(c.speed, [0.5, -0.25, 0.1, 0.2]);
        // Ten minutes at 45 frames a second.
        let steps = 27_000;
        for step in 1..=steps {
            c.advance(&s, start + f64::from(step) * dt, dt);
        }
        let now = start + f64::from(steps) * dt;
        for (i, tiles) in [20.0, 20.0, 40.0, 40.0].into_iter().enumerate() {
            let straight = f64::from(c.speed[i]) * now;
            // An offset may be whole repeats of 32 tiles away.
            let apart = (f64::from(c.offset[i]) - straight) / (32.0 * tiles);
            let apart = (apart - apart.round()) * 32.0;
            assert!(apart.abs() < 1e-5, "offset {i} is {apart} tiles away");
        }
    }

    #[test]
    fn cloud_scroll_ping_pong_swings_and_flips() {
        let s = ScrollingLight {
            enabled: true,
            u_speed: 0.0,
            v_speed: 0.0,
            mask_u_speed: 0.0,
            mask_v_speed: 0.0,
            ping_pong_time: 2.0,
            ping_pong_speed: [1.0, 0.0],
            ..ScrollingLight::default()
        };
        let mut c = CloudScroll::default();
        // Start at clock 0: phase 0, sign 1, speed 1 * (1 - 0) = 1, step 0.
        c.advance(&s, 0.0, 0.0);
        assert_eq!(c.offset[0], 0.0);
        // Phase 0.5: speed 1 * (1 - 0.25) = 0.75 over 1 s.
        c.advance(&s, 1.0, 1.0);
        assert!((c.offset[0] - 0.75).abs() < 1e-6);
        // Phase 1.5 passes 1, becomes -0.5 and the sign flips:
        // speed -1 * (1 - 0.25) = -0.75 over 2 s.
        c.advance(&s, 3.0, 2.0);
        assert!((c.offset[0] - (0.75 - 1.5)).abs() < 1e-6);
    }

    #[test]
    fn scrolling_light_reads_ping_pong_and_game_defaults() {
        let p = Profile::read(
            "clouds",
            "~0|3|31|enable_scrolling_light_textures|4|true|22|texture_ping_pong_time|1|3|25|texture_ping_pong_u_speed|3|0.2|",
        )
        .expect("profile");
        let s = Lighting::of(&p).scrolling;
        assert!(s.enabled);
        assert_eq!(s.ping_pong_time, 3.0);
        assert_eq!(s.ping_pong_speed, [0.2, 0.0]);
        assert_eq!(s.tile_rate, 7.0);
        assert_eq!(s.u_speed, 0.5);
        assert_eq!(s.mask_tile_rate, 5.0);
        assert_eq!(s.mask_v_speed, -0.2);
        assert_eq!(s.final_brightness, 0.0);
    }

    /// The front end's Imperial hangar, which one of its lightings names as a
    /// sky, is a room to stand in; its starfield is a sky.
    #[test]
    fn the_creator_s_hangar_is_a_place_and_its_stars_a_sky() {
        let Some(root) = Install::find() else {
            eprintln!("skipping: no SWTOR install found");
            return;
        };
        let install = Install::open(&root).expect("open SWTOR install");
        let front_end = "livecontent/systemgenerated/3758002374";
        let parsed = crate::areas::ParsedArea::read(&install, front_end).expect("the front end");
        let zones = room_zones_from(&parsed).expect("its lighting");
        assert!(
            zones
                .iter()
                .any(|z| z.lighting.skyscene_room.as_deref() == Some("imperial_char_create")),
            "a lighting names the hangar as its sky"
        );
        assert!(place_not_sky(&parsed, &zones, "imperial_char_create"));
        assert!(!place_not_sky(&parsed, &zones, "skyscene_space"));
    }

    fn make_vertical_portal(
        from: &str,
        to: &str,
        center: [f32; 3],
        half_w: f32,
        half_h: f32,
    ) -> RoomPortal {
        let corners = [
            [center[0] - half_w, center[1] - half_h, center[2]],
            [center[0] + half_w, center[1] - half_h, center[2]],
            [center[0] + half_w, center[1] + half_h, center[2]],
            [center[0] - half_w, center[1] + half_h, center[2]],
        ];
        RoomPortal {
            from: from.to_string(),
            to: to.to_string(),
            center,
            corners,
            normal: [0.0, 0.0, -1.0],
            axis_u: [1.0, 0.0, 0.0],
            axis_v: [0.0, 1.0, 0.0],
            half_extents_xz: [half_w, half_h],
        }
    }

    #[test]
    fn leads_outdoors_follows_doorways_and_lists_both_ways() {
        let outdoor = std::collections::HashSet::from(["valley".to_string()]);
        let doors = [
            make_vertical_portal("valley", "porch", [0.0; 3], 1.0, 1.0),
            make_vertical_portal("hall", "porch", [0.0; 3], 1.0, 1.0),
        ];
        let lists =
            std::collections::HashMap::from([("vault".to_string(), vec!["hall".to_string()])]);
        for room in ["valley", "Porch", "hall", "vault"] {
            assert!(leads_outdoors(room, &outdoor, &doors, &lists), "{room}");
        }
        assert!(!leads_outdoors("cellar", &outdoor, &doors, &lists));
    }

    #[test]
    fn portal_crossed_switches_only_through_doorway_bounds() {
        let portals = vec![make_vertical_portal(
            "room_a",
            "room_b",
            [0.0, 1.5, -10.0],
            2.0,
            2.0,
        )];
        let outdoor = std::collections::HashSet::new();
        let indoor = std::collections::HashSet::from(["room_a".to_string(), "room_b".to_string()]);

        // Walking straight through the doorway switches room_a -> room_b.
        assert_eq!(
            portal_crossed(
                &portals,
                "room_a",
                false,
                &outdoor,
                &indoor,
                [0.5, 1.0, -9.5],
                [0.5, 1.0, -10.5],
            ),
            Some("room_b")
        );

        // Walking past the plane outside the doorway width does not switch.
        assert_eq!(
            portal_crossed(
                &portals,
                "room_a",
                false,
                &outdoor,
                &indoor,
                [5.0, 1.0, -9.5],
                [5.0, 1.0, -10.5],
            ),
            None
        );

        // Walking back through the doorway switches room_b -> room_a.
        assert_eq!(
            portal_crossed(
                &portals,
                "room_b",
                false,
                &outdoor,
                &indoor,
                [0.0, 1.0, -10.5],
                [0.0, 1.0, -9.5],
            ),
            Some("room_a")
        );
    }

    fn test_view_proj(eye: [f32; 3], target: [f32; 3]) -> [[f32; 4]; 4] {
        let f = norm3(sub3(target, eye), [0.0, 0.0, -1.0]);
        let r = norm3(
            [
                f[1] * 0.0 - f[2] * 1.0,
                f[2] * 0.0 - f[0] * 0.0,
                f[0] * 1.0 - f[1] * 0.0,
            ],
            [1.0, 0.0, 0.0],
        );
        let u = [
            r[1] * f[2] - r[2] * f[1],
            r[2] * f[0] - r[0] * f[2],
            r[0] * f[1] - r[1] * f[0],
        ];
        let aspect = 16.0_f32 / 9.0;
        let fov_tan = (30.0_f32.to_radians()).tan();
        let sx = 1.0 / (aspect * fov_tan);
        let sy = 1.0 / fov_tan;
        let (near, far) = (0.1_f32, 200.0_f32);
        let sz = far / (near - far);
        let tz = (near * far) / (near - far);
        let tx = -dot3(r, eye);
        let ty = -dot3(u, eye);
        let tz_view = -dot3(f, eye);
        [
            [r[0] * sx, u[0] * sy, -f[0] * sz, f[0]],
            [r[1] * sx, u[1] * sy, -f[1] * sz, f[1]],
            [r[2] * sx, u[2] * sy, -f[2] * sz, f[2]],
            [tx * sx, ty * sy, -tz_view * sz + tz, tz_view],
        ]
    }

    #[test]
    fn visible_rooms_through_portals_reaches_arbitrary_depth_and_culls_walls() {
        let portals = vec![
            make_vertical_portal("r0", "r1", [0.0, 1.0, -10.0], 2.0, 2.0),
            make_vertical_portal("r1", "r2", [0.0, 1.0, -20.0], 2.0, 2.0),
            make_vertical_portal("r2", "r3", [0.0, 1.0, -30.0], 2.0, 2.0),
            make_vertical_portal("r3", "r4", [0.0, 1.0, -40.0], 2.0, 2.0),
            // Offset doorway far to the right in r1; clipped out when looking through r0->r1.
            make_vertical_portal("r1", "side_room", [30.0, 1.0, -15.0], 2.0, 2.0),
        ];
        let outdoor = std::collections::HashSet::new();
        let eye = [0.0_f32, 1.0, 0.0];
        let forward_proj = test_view_proj(eye, [0.0, 1.0, -10.0]);
        let visible =
            visible_rooms_through_portals("r0", false, &outdoor, eye, forward_proj, &portals);
        for r in ["r0", "r1", "r2", "r3", "r4"] {
            assert!(
                visible.contains(r),
                "{r} should be visible through 4-hop corridor"
            );
        }
        assert!(
            !visible.contains("side_room"),
            "side_room outside the r0->r1 portal frustum should stay culled"
        );

        // Looking away (+Z) sees only r0.
        let backward_proj = test_view_proj(eye, [0.0, 1.0, 10.0]);
        let away =
            visible_rooms_through_portals("r0", false, &outdoor, eye, backward_proj, &portals);
        assert_eq!(away.len(), 1);
        assert!(away.contains("r0"));
    }

    #[test]
    fn visible_rooms_with_pvs_falls_back_to_room_meta_when_portals_missing() {
        let eye = [0.0, 1.0, 0.0];
        let forward_proj = test_view_proj(eye, [0.0, 1.0, -10.0]);
        let outdoor = std::collections::HashSet::new();
        let portals = vec![make_vertical_portal("r0", "r1", [0.0, 1.0, -2.0], 2.0, 2.0)];
        let mut pvs = std::collections::HashMap::new();
        pvs.insert(
            "r0".to_string(),
            vec!["r1".to_string(), "r_no_portal".to_string()],
        );
        pvs.insert("r_isolated".to_string(), vec!["r_neighbor".to_string()]);

        // r0 has a portal to r1 (visible forward) and a RoomMeta neighbor
        // r_no_portal that has no portal quads at all.
        let vis = visible_rooms_with_pvs("r0", false, &outdoor, eye, forward_proj, &portals, &pvs)
            .expect("PVS should be active");
        assert!(vis.contains("r0"));
        assert!(vis.contains("r1"));
        assert!(vis.contains("r_no_portal"));
        assert!(!vis.contains("r_isolated"));

        // r_isolated has no portal quads at all, so it falls back to its
        // RoomMeta::visible_rooms list.
        let iso = visible_rooms_with_pvs(
            "r_isolated",
            false,
            &outdoor,
            eye,
            forward_proj,
            &portals,
            &pvs,
        )
        .expect("fallback PVS should be active");
        assert!(iso.contains("r_isolated"));
        assert!(iso.contains("r_neighbor"));
        assert!(!iso.contains("r0"));

        // When neither portals nor PVS exist, returns None so nothing is culled.
        let empty_pvs = std::collections::HashMap::new();
        assert!(
            visible_rooms_with_pvs("r0", false, &outdoor, eye, forward_proj, &[], &empty_pvs)
                .is_none()
        );

        // When the area has portals and PVS for other rooms, an unknown room
        // with neither a portal nor a PVS entry must still return None.
        assert!(
            visible_rooms_with_pvs(
                "r_unknown",
                false,
                &outdoor,
                eye,
                forward_proj,
                &portals,
                &pvs,
            )
            .is_none()
        );

        // An explicit empty PVS entry means the room is known and sealed.
        let mut sealed_pvs = pvs.clone();
        sealed_pvs.insert("r_sealed".to_string(), Vec::new());
        let sealed = visible_rooms_with_pvs(
            "r_sealed",
            false,
            &outdoor,
            eye,
            forward_proj,
            &portals,
            &sealed_pvs,
        )
        .expect("explicit empty PVS entry should remain active");
        assert_eq!(sealed.len(), 1);
        assert!(sealed.contains("r_sealed"));
    }

    #[test]
    fn visible_rooms_with_pvs_keeps_outdoor_and_oblique_doorway_rooms() {
        let eye = [0.0, 1.0, 0.0];
        // Looking away (+Z) from the r0 -> r1 doorway at -Z.
        let backward_proj = test_view_proj(eye, [0.0, 1.0, 10.0]);
        let outdoor = std::collections::HashSet::from(["out_a".to_string(), "out_b".to_string()]);
        let portals = vec![
            make_vertical_portal("out_a", "int_1", [0.0, 1.0, -2.0], 2.0, 2.0),
            make_vertical_portal("out_b", "int_2", [10.0, 1.0, -2.0], 2.0, 2.0),
            make_vertical_portal("int_2", "deep_int", [10.0, 1.0, -10.0], 2.0, 2.0),
        ];
        let pvs = std::collections::HashMap::new();

        // Standing in out_a (outdoor): returns None so no exterior rooms or
        // protruding cliffs/buildings are culled at any viewing angle.
        assert!(
            visible_rooms_with_pvs("out_a", false, &outdoor, eye, backward_proj, &portals, &pvs,)
                .is_none()
        );

        // Standing in an indoor room (int_2) looking away from portals:
        // 1-hop neighbors (out_b, deep_int) stay visible, while unrelated
        // rooms behind closed walls (int_1) stay culled.
        let vis =
            visible_rooms_with_pvs("int_2", false, &outdoor, eye, backward_proj, &portals, &pvs)
                .expect("indoor PVS should be active");
        assert!(vis.contains("int_2"));
        assert!(vis.contains("out_b"));
        assert!(vis.contains("deep_int"));
        assert!(!vis.contains("int_1"));
    }

    #[test]
    fn visible_rooms_with_pvs_includes_all_outdoor_rooms_from_entrance() {
        let eye = [0.0, 1.0, 0.0];
        let backward_proj = test_view_proj(eye, [0.0, 1.0, 10.0]);
        let outdoor = std::collections::HashSet::from([
            "valley_gate".to_string(),
            "sith_academy_ext".to_string(),
            "distant_cliff".to_string(),
        ]);
        let portals = vec![
            make_vertical_portal("entrance", "valley_gate", [0.0, 1.0, -2.0], 2.0, 2.0),
            make_vertical_portal("entrance", "inner_hall", [0.0, 1.0, 4.0], 2.0, 2.0),
        ];
        let mut pvs = std::collections::HashMap::new();
        pvs.insert("alcove".to_string(), vec!["valley_gate".to_string()]);

        // Standing in an indoor entrance connected to one outdoor room keeps
        // every outdoor room visible regardless of camera viewing direction.
        let vis = visible_rooms_with_pvs(
            "entrance",
            false,
            &outdoor,
            eye,
            backward_proj,
            &portals,
            &pvs,
        )
        .expect("entrance PVS should be active");
        assert!(vis.contains("entrance"));
        assert!(vis.contains("inner_hall"));
        assert!(vis.contains("valley_gate"));
        assert!(vis.contains("sith_academy_ext"));
        assert!(vis.contains("distant_cliff"));

        // Same when connected via RoomMeta::visible_rooms without portal quads.
        let alcove_vis = visible_rooms_with_pvs(
            "alcove",
            false,
            &outdoor,
            eye,
            backward_proj,
            &portals,
            &pvs,
        )
        .expect("alcove PVS should be active");
        assert!(alcove_vis.contains("alcove"));
        assert!(alcove_vis.contains("valley_gate"));
        assert!(alcove_vis.contains("sith_academy_ext"));
        assert!(alcove_vis.contains("distant_cliff"));
    }

    #[test]
    fn visible_rooms_with_pvs_reaches_outdoor_across_multi_hop_portals_and_matches_everywhere() {
        assert!(is_global_room("*everywhere*"));
        assert!(is_global_room("*EVERYWHERE*"));
        assert!(is_global_room("_everywhere_"));
        assert!(is_global_room("default"));

        let eye = [0.0, 1.0, 0.0];
        let forward_proj = test_view_proj(eye, [0.0, 1.0, -10.0]);
        let backward_proj = test_view_proj(eye, [0.0, 1.0, 10.0]);
        let outdoor = std::collections::HashSet::from([
            "valley_gate".to_string(),
            "korriban_valley".to_string(),
        ]);
        let portals = vec![
            make_vertical_portal("inner_alcove", "vestibule", [0.0, 1.0, -2.0], 2.0, 2.0),
            make_vertical_portal("vestibule", "valley_gate", [0.0, 1.0, -6.0], 2.0, 2.0),
        ];
        let pvs = std::collections::HashMap::new();

        // Looking through the 2-hop doorway reaches outdoor rooms.
        let vis_fwd = visible_rooms_with_pvs(
            "inner_alcove",
            false,
            &outdoor,
            eye,
            forward_proj,
            &portals,
            &pvs,
        )
        .expect("multi-hop PVS should be active");
        assert!(vis_fwd.contains("inner_alcove"));
        assert!(vis_fwd.contains("vestibule"));
        assert!(vis_fwd.contains("valley_gate"));
        assert!(vis_fwd.contains("korriban_valley"));

        // Looking away from the 2-hop doorway keeps 1-hop vestibule visible
        // while culling outdoor valley rooms.
        let vis_back = visible_rooms_with_pvs(
            "inner_alcove",
            false,
            &outdoor,
            eye,
            backward_proj,
            &portals,
            &pvs,
        )
        .expect("multi-hop PVS should be active");
        assert!(vis_back.contains("inner_alcove"));
        assert!(vis_back.contains("vestibule"));
        assert!(!vis_back.contains("valley_gate"));
        assert!(!vis_back.contains("korriban_valley"));
    }

    #[test]
    fn tython_portal_quads_have_doorway_extents() -> Result<(), String> {
        let Some(root) = Install::find() else {
            return Ok(());
        };
        let install = Install::open(&root).map_err(|error| error.to_string())?;
        let Ok(parsed) = crate::areas::ParsedArea::read(&install, "4611686019869492753") else {
            return Ok(());
        };
        let quads = room_portal_quads_from(&parsed);
        assert!(
            !quads.is_empty(),
            "Tython should have \\engine\\portal.p quads"
        );
        assert!(
            quads
                .iter()
                .any(|p| p.from == "gnarls_retreat_int_a" || p.to == "gnarls_retreat_int_a"),
            "gnarls_retreat_int_a should be connected by a portal quad"
        );
        let min_w = quads
            .iter()
            .map(|p| p.half_extents_xz[0] * 2.0)
            .fold(f32::INFINITY, f32::min);
        let max_w = quads
            .iter()
            .map(|p| p.half_extents_xz[0] * 2.0)
            .fold(0.0_f32, f32::max);
        assert!(
            min_w > 0.1 && max_w < 500.0,
            "portal widths should be sane world metres: min={min_w} max={max_w}"
        );
        Ok(())
    }

    #[test]
    fn portal_crossed_paired_doorway_switches_once_without_flipping_back() {
        // Models the Jedi Knight Defender commons <-> cockpit doorway:
        // commons -> cockpit sits at z = -34.798, cockpit -> commons sits at z = -34.204.
        let portals = vec![
            make_vertical_portal("commons", "cockpit", [0.0, 17.4, -34.798], 1.5, 2.2),
            make_vertical_portal("cockpit", "commons", [0.0, 17.4, -34.204], 1.5, 2.2),
        ];
        let outdoor = std::collections::HashSet::new();
        let indoor =
            std::collections::HashSet::from(["commons".to_string(), "cockpit".to_string()]);

        // Walking from commons toward cockpit: crossing cockpit->commons at -34.204 stays in commons.
        let mut room = "commons";
        for step in [
            ([0.0, 16.0, -33.0], [0.0, 16.0, -34.5]),
            ([0.0, 16.0, -34.5], [0.0, 16.0, -35.0]),
            ([0.0, 16.0, -35.0], [0.0, 16.0, -36.5]),
        ] {
            if let Some(next) =
                portal_crossed(&portals, room, false, &outdoor, &indoor, step.0, step.1)
            {
                room = next;
            }
        }
        assert_eq!(
            room, "cockpit",
            "should switch once into cockpit and stay there"
        );

        // Walking back from cockpit toward commons: crossing commons->cockpit at -34.798 stays in cockpit,
        // then crossing cockpit->commons at -34.204 switches back to commons.
        for step in [
            ([0.0, 16.0, -36.5], [0.0, 16.0, -34.5]),
            ([0.0, 16.0, -34.5], [0.0, 16.0, -33.0]),
        ] {
            if let Some(next) =
                portal_crossed(&portals, room, false, &outdoor, &indoor, step.0, step.1)
            {
                room = next;
            }
        }
        assert_eq!(room, "commons", "should switch once back into commons");
    }

    #[test]
    fn defender_ship_portal_crossing_switches_once_at_cockpit_doorway() -> Result<(), String> {
        let Some(root) = Install::find() else {
            return Ok(());
        };
        let install = Install::open(&root).map_err(|error| error.to_string())?;
        let Ok(parsed) = crate::areas::ParsedArea::read(&install, "4611686051284476033") else {
            return Ok(());
        };
        let portals = room_portal_quads_from(&parsed);
        let zones = room_zones_from(&parsed)?;
        let outdoor: std::collections::HashSet<String> = zones
            .iter()
            .filter(|z| z.lighting.outdoor)
            .map(|z| z.room.to_ascii_lowercase())
            .collect();
        let indoor: std::collections::HashSet<String> = zones
            .iter()
            .filter(|z| !z.lighting.outdoor)
            .map(|z| z.room.to_ascii_lowercase())
            .collect();

        let mut room = "spc_ps_jedi_int_commons";
        for z in (-370..-335).rev() {
            let prev = [0.0, 16.5, (z + 1) as f32 * 0.1];
            let next = [0.0, 16.5, z as f32 * 0.1];
            if let Some(r) = portal_crossed(&portals, room, false, &outdoor, &indoor, prev, next) {
                room = r;
            }
        }
        assert_eq!(room, "spc_ps_jedi_int_cockpit");
        Ok(())
    }

    #[test]
    fn room_tracker_switches_on_missed_indoor_portal_without_waiting_15m() {
        let indoor = Lighting::of(&Profile::read("room", SHIP).unwrap());
        let zones = vec![
            RoomZone {
                room: "room_a".into(),
                min: [-10.0, 0.0, -5.0],
                max: [0.0, 4.0, 5.0],
                lighting: indoor.clone(),
            },
            RoomZone {
                room: "room_b".into(),
                min: [0.0, 0.0, -5.0],
                max: [10.0, 4.0, 5.0],
                lighting: indoor.clone(),
            },
            RoomZone {
                room: "room_c".into(),
                min: [-10.0, 0.0, 5.0],
                max: [0.0, 4.0, 15.0],
                lighting: indoor,
            },
        ];
        // room_a has a portal to room_c, but NO portal to room_b (missing portal).
        let portals = vec![make_vertical_portal(
            "room_a",
            "room_c",
            [-5.0, 2.0, 5.0],
            2.0,
            2.0,
        )];
        let outdoor = std::collections::HashSet::new();
        let indoor_set = std::collections::HashSet::from([
            "room_a".to_string(),
            "room_b".to_string(),
            "room_c".to_string(),
        ]);

        let mut tracker = RoomTracker::default();
        assert_eq!(
            tracker.update(
                &zones,
                |z| z,
                &portals,
                &outdoor,
                &indoor_set,
                [-5.0, 1.0, 0.0],
                None,
                true,
            ),
            Some(0)
        );
        // Walk across into room_b (only 1.5 m outside room_a, NOT 15 m).
        assert_eq!(
            tracker.update(
                &zones,
                |z| z,
                &portals,
                &outdoor,
                &indoor_set,
                [1.5, 1.0, 0.0],
                None,
                false,
            ),
            Some(1),
            "entering an unlinked indoor room without a portal must switch promptly instead of sticking for 15 m"
        );
    }

    #[test]
    fn room_tracker_uses_floor_owner_for_stacked_caves_and_guards_ship_hull() {
        let mut indoor = Lighting::of(&Profile::read("room", SHIP).unwrap());
        indoor.outdoor = false;
        let mut outdoor_light = indoor.clone();
        outdoor_light.outdoor = true;

        // Overlapping/stacked cave rooms + an enclosing outdoor hull.
        let zones = vec![
            RoomZone {
                room: "ship_hull".into(),
                min: [-20.0, -5.0, -20.0],
                max: [20.0, 20.0, 20.0],
                lighting: outdoor_light,
            },
            RoomZone {
                room: "cave_lower".into(),
                min: [-10.0, 0.0, -10.0],
                max: [10.0, 6.0, 10.0],
                lighting: indoor.clone(),
            },
            RoomZone {
                room: "cave_upper".into(),
                min: [-10.0, 4.0, -10.0],
                max: [10.0, 10.0, 10.0],
                lighting: indoor,
            },
        ];
        let outdoor_set = std::collections::HashSet::from(["ship_hull".to_string()]);
        let indoor_set =
            std::collections::HashSet::from(["cave_lower".to_string(), "cave_upper".to_string()]);

        // In the vertical overlap band (y = 5.0), floor owner disambiguates cave_upper vs cave_lower.
        let mut tracker = RoomTracker::default();
        assert_eq!(
            tracker.update(
                &zones,
                |z| z,
                &[],
                &outdoor_set,
                &indoor_set,
                [0.0, 5.0, 0.0],
                Some("cave_upper"),
                true,
            ),
            Some(2)
        );
        // Moving onto cave_lower's floor switches immediately even without a portal.
        assert_eq!(
            tracker.update(
                &zones,
                |z| z,
                &[],
                &outdoor_set,
                &indoor_set,
                [0.5, 4.5, 0.0],
                Some("cave_lower"),
                false,
            ),
            Some(1)
        );
        // Standing on a shared outdoor hull floor inside an indoor room must NOT
        // override the indoor room with the outdoor hull.
        assert_eq!(
            tracker.update(
                &zones,
                |z| z,
                &[],
                &outdoor_set,
                &indoor_set,
                [0.6, 2.0, 0.0],
                Some("ship_hull"),
                false,
            ),
            Some(1),
            "shared exterior hull collider must not override interior room lighting"
        );
    }

    #[test]
    fn lamp_spills_through_direct_portal_and_blocks_solid_walls() {
        let portals = vec![
            make_vertical_portal("r0", "r1", [0.0, 1.5, -10.0], 2.0, 2.0),
            make_vertical_portal("r1", "r2", [0.0, 1.5, -20.0], 2.0, 2.0),
        ];
        let outdoor = std::collections::HashSet::new();
        // Lamp in r1 at z = -12 with range 8 reaches portal at z = -10.
        assert!(lamp_spills_through_direct_portal(
            &portals,
            "r0",
            false,
            &outdoor,
            "r1",
            [0.0, 2.0, -12.0],
            8.0,
        ));
        // Lamp in r1 too far from portal (z = -18, range 4) does not spill into r0.
        assert!(!lamp_spills_through_direct_portal(
            &portals,
            "r0",
            false,
            &outdoor,
            "r1",
            [0.0, 2.0, -18.0],
            4.0,
        ));
        // Lamp in r2 (2 hops away, no direct portal to r0) never spills into r0.
        assert!(!lamp_spills_through_direct_portal(
            &portals,
            "r0",
            false,
            &outdoor,
            "r2",
            [0.0, 2.0, -11.0],
            20.0,
        ));
    }

    #[test]
    fn live_audit_four_areas_room_detection_portals_and_zones() -> Result<(), String> {
        let Some(root) = Install::find() else {
            return Ok(());
        };
        let install = Install::open(&root).map_err(|error| error.to_string())?;
        for (label, area_id) in [
            ("jedi_knight_ship", "4611686051284476033"),
            ("korriban_tomb", "4611686022825732973"),
            ("tython", "4611686019869492753"),
            ("republic_fleet", "4611686198204660000"),
        ] {
            let Ok(parsed) = crate::areas::ParsedArea::read(&install, area_id) else {
                continue;
            };
            let zones = room_zones_from(&parsed)?;
            let portals = room_portals_from(&parsed);
            let quads = room_portal_quads_from(&parsed);
            assert!(!zones.is_empty(), "{label}: expected room zones");
            assert!(!portals.is_empty(), "{label}: expected portal graph");
            assert!(!quads.is_empty(), "{label}: expected portal quads");
            if label == "jedi_knight_ship" {
                // Engine and lounge are separated by a solid bulkhead with no direct portal.
                let engine_neighbors = portals.get("spc_ps_jedi_int_engine");
                assert!(
                    engine_neighbors.is_none_or(|n| !n.contains("spc_ps_jedi_int_lounge")),
                    "engine and lounge must not share a direct portal"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn room_tracker_rejects_distant_indoor_floor_on_initial_lookup() {
        let mut indoor = Lighting::of(&Profile::read("room", SHIP).unwrap());
        indoor.outdoor = false;
        let mut outdoor_light = indoor.clone();
        outdoor_light.outdoor = true;

        let zones = vec![
            RoomZone {
                room: "Area".into(),
                min: [-100.0, -10.0, -100.0],
                max: [100.0, 100.0, 100.0],
                lighting: outdoor_light,
            },
            RoomZone {
                room: "basement".into(),
                min: [-10.0, 0.0, -10.0],
                max: [10.0, 5.0, 10.0],
                lighting: indoor,
            },
        ];
        let outdoor_set = std::collections::HashSet::from(["area".to_string()]);
        let indoor_set = std::collections::HashSet::from(["basement".to_string()]);

        let mut tracker = RoomTracker::default();
        // Standing on an outdoor bridge 15 m above the basement roof (y = 20).
        // Even if the downward ray hits the basement floor, RoomTracker must not
        // classify the bridge as the basement when current_zone is None.
        let picked = tracker.update(
            &zones,
            |z| z,
            &[],
            &outdoor_set,
            &indoor_set,
            [0.0, 20.0, 0.0],
            Some("basement"),
            true,
        );
        assert_eq!(picked, Some(0));
    }

    #[test]
    fn room_bounds_from_boxes_keeps_large_shell_outside_prop_iqr() {
        let boxes = vec![
            ([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]),
            ([1.0, 0.0, 0.0], [2.0, 1.0, 1.0]),
            ([2.0, 0.0, 0.0], [3.0, 1.0, 1.0]),
            ([3.0, 0.0, 0.0], [4.0, 1.0, 1.0]),
            ([4.0, 0.0, 0.0], [5.0, 1.0, 1.0]),
            // Stray tiny outlier prop far away: should still be filtered out.
            ([120.0, 0.0, 0.0], [121.0, 1.0, 1.0]),
            // Large hangar shell mesh centered at x = 40 (outside IQR fence): must be kept.
            ([20.0, 0.0, -10.0], [60.0, 12.0, 10.0]),
        ];
        let (min, max) = room_bounds_from_boxes(&boxes).expect("bounds");
        assert_eq!(min[0], 0.0);
        assert_eq!(
            max[0], 60.0,
            "large shell mesh must not be dropped by IQR filter"
        );
        assert!(
            max[0] < 100.0,
            "small far outlier prop must still be filtered"
        );
    }

    #[test]
    fn skyscene_room_none_sentinel_is_treated_as_absent() {
        let raw = "~0|3|13|skyscene_room|6|<none>|10|is_outdoor|5|false|16|illumination_map|0||";
        let profile = Profile::read("Area", raw).expect("parse profile");
        let lighting = Lighting::of(&profile);
        assert_eq!(lighting.skyscene_room, None);
    }

    #[test]
    fn live_odessen_and_tython_skyscene_data() -> Result<(), String> {
        let Some(root) = Install::find() else {
            return Ok(());
        };
        let install = Install::open(&root).map_err(|error| error.to_string())?;

        if let Ok(odessen) = crate::areas::ParsedArea::read(&install, "4611686303496684003") {
            let zones = room_zones_from(&odessen)?;
            assert!(
                zones
                    .iter()
                    .all(|z| z.lighting.skyscene_room.as_deref() != Some("<none>")),
                "Odessen zones must not expose <none> as a skyscene room"
            );
            let ext = zones
                .iter()
                .find(|z| z.room.eq_ignore_ascii_case("ext_main_platform"))
                .expect("Odessen ext_main_platform zone");
            assert_eq!(ext.lighting.skyscene_room.as_deref(), Some("z_skybox"));
            assert!(
                sky_anchor_from(&odessen, "z_skybox").is_some(),
                "Odessen z_skybox must have a camera anchor"
            );
            let fx = placed_effects_from(&odessen, "z_skybox");
            assert!(
                fx.iter()
                    .any(|e| e.spec.to_ascii_lowercase().contains("env_ode_skyscene_c9")),
                "Odessen z_skybox must include env_ode_skyscene_c9 fxplaceable"
            );
        }

        if let Ok(tython) = crate::areas::ParsedArea::read(&install, "4611686019869492753") {
            assert!(
                sky_anchor_from(&tython, "skyscene").is_some(),
                "Tython skyscene must have a camera anchor"
            );
            let fx = placed_effects_from(&tython, "skyscene");
            assert!(
                fx.iter()
                    .any(|e| e.spec.to_ascii_lowercase().contains("sky_tyt_moon_01")),
                "Tython skyscene must include sky_tyt_moon_01"
            );
            assert!(
                fx.iter()
                    .any(|e| e.spec.to_ascii_lowercase().contains("sky_tyt_moon_02")),
                "Tython skyscene must include sky_tyt_moon_02"
            );
            assert!(
                fx.iter()
                    .any(|e| e.spec.to_ascii_lowercase().contains("sky_tyt_sun_01")),
                "Tython skyscene must include sky_tyt_sun_01"
            );
        }

        Ok(())
    }
}
