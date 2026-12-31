//! The Graphics page's settings that are not window settings: the quality
//! preset and the options it sets, bloom, gamma, anti-aliasing, texture
//! filtering, shadow maps, view distance, grass, the colour-blind filter,
//! the upscaler and dynamic resolution.
//!
//! The names on screen and the option list follow SWTOR's own Preferences
//! window (its `Graphics_*` options and the labels in the preferences string
//! table). The values each choice stands for are OpenHero's: the game's own
//! numbers for most of these choices are not known. The game has no
//! upscaler or dynamic resolution options; those five are OpenHero's own.
//! Bending grass, cuttable grass, shoreline foam, more effect lights and blaster
//! bolt lights are OpenHero's own too.
//!
//! Window mode, resolution, vertical sync and the frame rate limit live in
//! the viewer's `display.txt` instead, because they must be read before the
//! window opens.

/// Graphics quality presets as the game names them, then "Custom", which the
/// preset shows once any option it sets was changed by hand.
pub const GRAPHICS_PRESETS: [&str; 6] = ["Low", "Medium", "High", "Very High", "Ultra", "Custom"];
/// The index of "Custom" in [`GRAPHICS_PRESETS`].
pub const PRESET_CUSTOM: usize = 5;

/// The first of [`GRAPHICS_PRESETS`] with lamp shadows: High. The game has none
/// on its two lowest presets.
pub const FIRST_PRESET_WITH_LAMP_SHADOWS: usize = 2;

/// How many lamps of a place are lit at once, in [`GRAPHICS_PRESETS`] order.
/// These are the game's own numbers for the same presets.
pub const LIT_LAMPS: [usize; 6] = [20, 28, 35, 40, 45, 45];

/// Anti-aliasing levels. "Off" removes SMAA from the main camera; the others
/// are SMAA's own Low, Medium, High and Ultra presets.
pub const ANTI_ALIASING: [&str; 5] = ["Off", "Low", "Medium", "High", "Ultra"];
/// [`ANTI_ALIASING`]'s default: High, the SMAA preset the camera used before
/// this option existed.
pub const DEFAULT_ANTI_ALIASING: usize = 3;

/// Upscalers. "Off" draws the 3D world at the window's full resolution.
/// "FSR 1.0" is AMD's FidelityFX Super Resolution 1.0, a spatial upscaler
/// that runs on any graphics card. "DLSS" is NVIDIA's Deep Learning Super
/// Sampling, which needs an NVIDIA RTX card and the Vulkan renderer.
pub const UPSCALERS: [&str; 3] = ["Off", "FSR 1.0", "DLSS"];
/// The index of "FSR 1.0" in [`UPSCALERS`].
pub const UPSCALER_FSR: usize = 1;
/// The index of "DLSS" in [`UPSCALERS`].
pub const UPSCALER_DLSS: usize = 2;

/// Upscaling quality modes: the name on screen and the share of the
/// window's width and height the 3D world is drawn at. The shares are the
/// ones AMD and NVIDIA publish for their modes of the same names. "Native"
/// draws at full resolution: DLSS then only anti-aliases (NVIDIA's DLAA),
/// and FSR 1.0 only sharpens.
pub const UPSCALE_QUALITY: [(&str, f32); 5] = [
    ("Native", 1.0),
    ("Quality", 1.0 / 1.5),
    ("Balanced", 1.0 / 1.7),
    ("Performance", 0.5),
    ("Ultra Performance", 1.0 / 3.0),
];
/// [`UPSCALE_QUALITY`]'s default: Quality.
pub const DEFAULT_UPSCALE_QUALITY: usize = 1;
/// The upscaler's default sharpening strength, from 0 (none) to 1.
pub const DEFAULT_UPSCALE_SHARPNESS: f32 = 0.5;

/// The lowest and highest frame rate the player can choose as dynamic
/// resolution's target, in frames per second. The setting is 0 for Auto.
pub const DYNAMIC_RESOLUTION_FPS_MIN: u32 = 20;
pub const DYNAMIC_RESOLUTION_FPS_MAX: u32 = 240;
/// How far one step of the Target Frame Rate slider moves.
pub const DYNAMIC_RESOLUTION_FPS_STEP: u32 = 5;

/// Turns any number into a valid Target Frame Rate setting. A value that
/// rounds to less than 10 becomes 0, which is Auto. Every other value is
/// clamped to [`DYNAMIC_RESOLUTION_FPS_MIN`] and
/// [`DYNAMIC_RESOLUTION_FPS_MAX`].
pub fn snap_dynamic_resolution_fps(value: f32) -> u32 {
    // The cast turns negative numbers and NaN into 0.
    let fps = value.round() as u32;
    if fps < DYNAMIC_RESOLUTION_FPS_MIN / 2 {
        0
    } else {
        fps.clamp(DYNAMIC_RESOLUTION_FPS_MIN, DYNAMIC_RESOLUTION_FPS_MAX)
    }
}

/// Texture anisotropy levels: the name on screen and the sampler's largest
/// anisotropy (1 is plain trilinear filtering).
pub const ANISOTROPY: [(&str, u16); 5] = [("Off", 1), ("2x", 2), ("4x", 4), ("8x", 8), ("16x", 16)];
/// [`ANISOTROPY`]'s default: 16x, the cap colour textures used before.
pub const DEFAULT_ANISOTROPY: usize = 4;

/// Directional shadow map sizes in pixels, as the Shadow Map Resolution
/// option offers them.
pub const SHADOW_MAP_SIZES: [usize; 4] = [512, 1024, 2048, 4096];
/// The most cascades Bevy's directional shadows support.
pub const MAX_SHADOW_CASCADES: usize = 4;

/// View distance levels: the name on screen and the distance in metres at
/// which placed props stop drawing.
pub const VIEW_DISTANCE: [(&str, f32); 4] = [
    ("Low", 100.0),
    ("Medium", 150.0),
    ("High", 200.0),
    ("Ultra", 300.0),
];
/// [`VIEW_DISTANCE`]'s default: High, the 200 m the viewer used before.
pub const DEFAULT_VIEW_DISTANCE: usize = 2;

/// Grass quality levels: the name on screen and the share of the area's
/// painted grass blades that are drawn (1.0 is every blade the game paints).
pub const GRASS_QUALITY: [(&str, f32); 3] = [("Low", 0.35), ("Medium", 0.65), ("High", 1.0)];
/// [`GRASS_QUALITY`]'s default: High.
pub const DEFAULT_GRASS_QUALITY: usize = 2;

/// How many of a hundred killing blows cut, its range and default.
pub const DISMEMBERMENT_RATE_MIN: u32 = 1;
pub const DISMEMBERMENT_RATE_MAX: u32 = 100;
pub const DEFAULT_DISMEMBERMENT_RATE: u32 = 33;

/// Grass render distance range and default, in metres.
pub const GRASS_DISTANCE_MIN: u32 = 10;
pub const GRASS_DISTANCE_MAX: u32 = 150;
pub const DEFAULT_GRASS_DISTANCE: u32 = 50;

/// Full screen gamma range and default. A higher value brightens the
/// picture's mid-tones.
pub const GAMMA_MIN: f32 = 0.5;
pub const GAMMA_MAX: f32 = 1.5;

/// Colour-blind filter modes, as the game names them.
pub const COLORBLIND: [&str; 4] = ["Off", "Protanopia", "Deuteranopia", "Tritanopia"];

/// The Graphics page's renderer settings, kept in `gameplay.txt`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Graphics {
    /// Index into [`GRAPHICS_PRESETS`].
    pub preset: usize,
    /// When false, no light casts a shadow map, whatever the shadow quality.
    pub shadows: bool,
    /// Index into [`ANTI_ALIASING`].
    pub anti_aliasing: usize,
    /// Index into [`ANISOTROPY`].
    pub anisotropy: usize,
    /// Directional shadow map size in pixels, one of [`SHADOW_MAP_SIZES`].
    pub shadow_map_size: usize,
    /// Directional shadow cascades, 1 to [`MAX_SHADOW_CASCADES`].
    pub shadow_cascades: usize,
    pub bloom: bool,
    /// When true, corners and creases darken with the game's ambient
    /// occlusion.
    pub ambient_occlusion: bool,
    /// When true, the sun's shadows have evenly blurred edges. When false, they
    /// have SWTOR's grainy ones.
    pub smooth_shadows: bool,
    /// Picture gamma, [`GAMMA_MIN`] to [`GAMMA_MAX`]; 1.0 leaves it unchanged.
    pub gamma: f32,
    /// Index into [`VIEW_DISTANCE`].
    pub view_distance: usize,
    /// When false, no terrain grass is drawn.
    pub ground_clutter: bool,
    /// Index into [`GRASS_QUALITY`].
    pub grass_quality: usize,
    /// Grass render distance in metres.
    pub grass_distance: u32,
    /// Index into [`COLORBLIND`].
    pub colorblind: usize,
    /// Index into [`UPSCALERS`].
    pub upscaler: usize,
    /// Index into [`UPSCALE_QUALITY`].
    pub upscale_quality: usize,
    /// Sharpening after upscaling, 0 to 1.
    pub upscale_sharpness: f32,
    /// When true and the upscaler is FSR 1.0, the renderer chooses the 3D
    /// world's resolution by itself to hold the target frame rate.
    pub dynamic_resolution: bool,
    /// Dynamic resolution's target in frames per second. 0 is Auto.
    pub dynamic_resolution_fps: u32,
    /// When true, draws the on-screen FPS, CPU, RAM, and GPU overlay.
    pub show_perf_overlay: bool,
    /// When true, a lightsaber blade burns glowing marks into the walls and
    /// floors it touches, and the characters it touches in an attack.
    pub saber_marks: bool,
    /// When true, a blaster bolt that hits a character leaves a glowing burn on
    /// the body.
    pub blaster_marks: bool,
    /// When true, a fast swing of a lightsaber leaves a fan of light.
    pub saber_smear: bool,
    /// When true, a lightsaber's blade is drawn round and not as flat planes.
    pub round_sabers: bool,
    /// When true, a phase wall the player can walk through is not drawn.
    pub hide_open_phase_walls: bool,
    /// When true, a lightsaber's killing blow can cut a part off an enemy.
    pub dismemberment: bool,
    /// When true, dismemberment can take a head off.
    pub decapitation: bool,
    /// When true, a cut enemy starts its death animation before it goes limp.
    pub animated_deaths: bool,
    /// How many of a hundred killing blows cut a part off.
    pub dismemberment_rate: u32,
    /// When true, uses the reduced-cost `MINSPEC` character/world shader tier.
    pub minspec_shaders: bool,
    /// When true, simulates cloth physics on non-player characters.
    pub npc_cloth_simulation: bool,
    /// When true, simulates cloth physics during conversations.
    pub conversation_cloth_simulation: bool,
    /// When true, conversations and the character screens blur what their
    /// cameras have out of focus.
    pub conversation_depth_of_field: bool,
    /// When true, terrain grass leans away from characters near it.
    pub bending_grass: bool,
    /// When true, lightsaber swings cut terrain grass, which grows back.
    pub cuttable_grass: bool,
    /// When true, a thin line of foam follows the edge of the water along land,
    /// objects and characters.
    pub shoreline_foam: bool,
    /// When true, up to 24 effect lights shine at once instead of 10.
    pub more_effect_lights: bool,
    /// When true, each visible blaster bolt carries a small light in its own
    /// colour. Bolt lights count towards the effect light limit.
    pub bolt_lights: bool,
}

impl Default for Graphics {
    fn default() -> Self {
        Self {
            preset: 2,
            shadows: true,
            anti_aliasing: DEFAULT_ANTI_ALIASING,
            anisotropy: DEFAULT_ANISOTROPY,
            shadow_map_size: 1024,
            shadow_cascades: 4,
            bloom: true,
            ambient_occlusion: true,
            smooth_shadows: true,
            gamma: 1.0,
            view_distance: DEFAULT_VIEW_DISTANCE,
            ground_clutter: true,
            grass_quality: DEFAULT_GRASS_QUALITY,
            grass_distance: DEFAULT_GRASS_DISTANCE,
            colorblind: 0,
            upscaler: 0,
            upscale_quality: DEFAULT_UPSCALE_QUALITY,
            upscale_sharpness: DEFAULT_UPSCALE_SHARPNESS,
            dynamic_resolution: false,
            dynamic_resolution_fps: 0,
            show_perf_overlay: false,
            saber_marks: true,
            blaster_marks: true,
            saber_smear: false,
            round_sabers: true,
            hide_open_phase_walls: false,
            dismemberment: false,
            decapitation: true,
            animated_deaths: true,
            dismemberment_rate: DEFAULT_DISMEMBERMENT_RATE,
            minspec_shaders: false,
            npc_cloth_simulation: true,
            conversation_cloth_simulation: true,
            conversation_depth_of_field: true,
            bending_grass: false,
            cuttable_grass: false,
            shoreline_foam: false,
            more_effect_lights: false,
            bolt_lights: false,
        }
    }
}

/// Everything one quality preset sets. The shadow quality, shadow distance
/// and prop detail fields are indexes and metres for `Gameplay`'s own
/// options.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PresetValues {
    pub anti_aliasing: usize,
    pub anisotropy: usize,
    pub shadows: bool,
    pub shadow_quality: usize,
    pub shadow_map_size: usize,
    pub shadow_cascades: usize,
    pub shadow_distance: u32,
    pub bloom: bool,
    pub ambient_occlusion: bool,
    pub view_distance: usize,
    pub prop_detail: usize,
    pub ground_clutter: bool,
    pub grass_quality: usize,
    pub grass_distance: u32,
}

/// The values of the presets Low, Medium, High, Very High and Ultra, in
/// [`GRAPHICS_PRESETS`] order.
pub const PRESET_VALUES: [PresetValues; 5] = [
    // Low
    PresetValues {
        anti_aliasing: 0,
        anisotropy: 1,
        shadows: true,
        shadow_quality: 0,
        shadow_map_size: 1024,
        shadow_cascades: 2,
        shadow_distance: 80,
        bloom: false,
        ambient_occlusion: false,
        view_distance: 0,
        prop_detail: 0,
        ground_clutter: false,
        grass_quality: 0,
        grass_distance: 30,
    },
    // Medium
    PresetValues {
        anti_aliasing: 1,
        anisotropy: 2,
        shadows: true,
        shadow_quality: 1,
        shadow_map_size: 1024,
        shadow_cascades: 3,
        shadow_distance: 110,
        bloom: true,
        ambient_occlusion: false,
        view_distance: 1,
        prop_detail: 1,
        ground_clutter: true,
        grass_quality: 0,
        grass_distance: 40,
    },
    // High: the defaults every option had before this page existed.
    PresetValues {
        anti_aliasing: 3,
        anisotropy: 4,
        shadows: true,
        shadow_quality: 1,
        shadow_map_size: 1024,
        shadow_cascades: 4,
        shadow_distance: 140,
        bloom: true,
        ambient_occlusion: true,
        view_distance: 2,
        prop_detail: 2,
        ground_clutter: true,
        grass_quality: 2,
        grass_distance: 50,
    },
    // Very High
    PresetValues {
        anti_aliasing: 3,
        anisotropy: 4,
        shadows: true,
        shadow_quality: 2,
        shadow_map_size: 2048,
        shadow_cascades: 4,
        shadow_distance: 180,
        bloom: true,
        ambient_occlusion: true,
        view_distance: 2,
        prop_detail: 2,
        ground_clutter: true,
        grass_quality: 2,
        grass_distance: 70,
    },
    // Ultra
    PresetValues {
        anti_aliasing: 4,
        anisotropy: 4,
        shadows: true,
        shadow_quality: 2,
        shadow_map_size: 4096,
        shadow_cascades: 4,
        shadow_distance: 500,
        bloom: true,
        ambient_occlusion: true,
        view_distance: 3,
        prop_detail: 3,
        ground_clutter: true,
        grass_quality: 2,
        grass_distance: 100,
    },
];

impl Graphics {
    /// True when the ambient occlusion pass runs. The simplified shaders do
    /// not read its picture, so it stays off with them.
    pub fn ambient_occlusion_active(self) -> bool {
        self.ambient_occlusion && !self.minspec_shaders && self.preset != 0
    }

    pub fn preset_name(self) -> &'static str {
        GRAPHICS_PRESETS[self.preset.min(GRAPHICS_PRESETS.len() - 1)]
    }

    pub fn anti_aliasing_name(self) -> &'static str {
        ANTI_ALIASING[self.anti_aliasing.min(ANTI_ALIASING.len() - 1)]
    }

    pub fn anisotropy_name(self) -> &'static str {
        ANISOTROPY[self.anisotropy.min(ANISOTROPY.len() - 1)].0
    }

    /// The largest sampler anisotropy textures may use.
    pub fn max_anisotropy(self) -> u16 {
        ANISOTROPY[self.anisotropy.min(ANISOTROPY.len() - 1)].1
    }

    /// The shadow map size, snapped to one of [`SHADOW_MAP_SIZES`].
    pub fn shadow_map_size(self) -> usize {
        SHADOW_MAP_SIZES
            .iter()
            .copied()
            .find(|&s| s >= self.shadow_map_size)
            .unwrap_or(SHADOW_MAP_SIZES[SHADOW_MAP_SIZES.len() - 1])
    }

    /// How many lamps of a place are lit at once ([`LIT_LAMPS`]).
    pub fn lit_lamps(self) -> usize {
        LIT_LAMPS[self.preset.min(PRESET_CUSTOM)]
    }

    pub fn shadow_cascades(self) -> usize {
        self.shadow_cascades.clamp(1, MAX_SHADOW_CASCADES)
    }

    pub fn gamma(self) -> f32 {
        if self.gamma.is_finite() {
            self.gamma.clamp(GAMMA_MIN, GAMMA_MAX)
        } else {
            1.0
        }
    }

    pub fn view_distance_name(self) -> &'static str {
        VIEW_DISTANCE[self.view_distance.min(VIEW_DISTANCE.len() - 1)].0
    }

    /// The prop draw distance in metres.
    pub fn view_distance_metres(self) -> f32 {
        VIEW_DISTANCE[self.view_distance.min(VIEW_DISTANCE.len() - 1)].1
    }

    pub fn grass_quality_name(self) -> &'static str {
        GRASS_QUALITY[self.grass_quality.min(GRASS_QUALITY.len() - 1)].0
    }

    /// The share of painted grass blades drawn, 0 when ground clutter is off.
    pub fn grass_density(self) -> f32 {
        if !self.ground_clutter {
            return 0.0;
        }
        GRASS_QUALITY[self.grass_quality.min(GRASS_QUALITY.len() - 1)].1
    }

    pub fn grass_distance(self) -> u32 {
        self.grass_distance
            .clamp(GRASS_DISTANCE_MIN, GRASS_DISTANCE_MAX)
    }

    pub fn colorblind_name(self) -> &'static str {
        COLORBLIND[self.colorblind.min(COLORBLIND.len() - 1)]
    }

    pub fn upscaler(self) -> usize {
        self.upscaler.min(UPSCALERS.len() - 1)
    }

    pub fn upscaler_name(self) -> &'static str {
        UPSCALERS[self.upscaler()]
    }

    pub fn upscale_quality(self) -> usize {
        self.upscale_quality.min(UPSCALE_QUALITY.len() - 1)
    }

    pub fn upscale_quality_name(self) -> &'static str {
        UPSCALE_QUALITY[self.upscale_quality()].0
    }

    /// How many of a hundred killing blows cut a part off.
    pub fn dismemberment_rate(self) -> u32 {
        self.dismemberment_rate
            .clamp(DISMEMBERMENT_RATE_MIN, DISMEMBERMENT_RATE_MAX)
    }

    /// The share of the window's width and height the 3D world is drawn at
    /// while an upscaler is on.
    pub fn render_scale(self) -> f32 {
        UPSCALE_QUALITY[self.upscale_quality()].1
    }

    pub fn upscale_sharpness(self) -> f32 {
        if self.upscale_sharpness.is_finite() {
            self.upscale_sharpness.clamp(0.0, 1.0)
        } else {
            DEFAULT_UPSCALE_SHARPNESS
        }
    }

    /// True when dynamic resolution is on and the upscaler is FSR 1.0, the
    /// only upscaler it works with. The upscaling quality is not used then.
    pub fn dynamic_resolution_active(self) -> bool {
        self.dynamic_resolution && self.upscaler() == UPSCALER_FSR
    }

    /// The target frame rate the player chose, or `None` for Auto.
    pub fn dynamic_resolution_fps(self) -> Option<u32> {
        (self.dynamic_resolution_fps > 0).then(|| {
            self.dynamic_resolution_fps
                .clamp(DYNAMIC_RESOLUTION_FPS_MIN, DYNAMIC_RESOLUTION_FPS_MAX)
        })
    }

    /// One line per setting, appended to `gameplay.txt`.
    pub fn to_text(self) -> String {
        format!(
            "graphics_preset {}\nshadows {}\nanti_aliasing {}\nanisotropy {}\nshadow_map_size {}\nshadow_cascades {}\nbloom {}\nambient_occlusion {}\nsmooth_shadows {}\ngamma {:.2}\nview_distance {}\nground_clutter {}\ngrass_quality {}\ngrass_distance {}\ncolorblind {}\nupscaler {}\nupscale_quality {}\nupscale_sharpness {:.2}\ndynamic_resolution {}\ndynamic_resolution_fps {}\nshow_perf_overlay {}\nsaber_marks {}\nblaster_marks {}\nsaber_smear {}\nround_sabers {}\nhide_open_phase_walls {}\ndismemberment {}\ndecapitation {}\nanimated_deaths {}\ndismemberment_rate {}\nminspec_shaders {}\nnpc_cloth_simulation {}\nconversation_cloth_simulation {}\nconversation_depth_of_field {}\nbending_grass {}\ncuttable_grass {}\nshoreline_foam {}\nmore_effect_lights {}\nbolt_lights {}\n",
            key(self.preset_name()),
            u8::from(self.shadows),
            key(self.anti_aliasing_name()),
            key(self.anisotropy_name()),
            self.shadow_map_size(),
            self.shadow_cascades(),
            u8::from(self.bloom),
            u8::from(self.ambient_occlusion),
            u8::from(self.smooth_shadows),
            self.gamma(),
            key(self.view_distance_name()),
            u8::from(self.ground_clutter),
            key(self.grass_quality_name()),
            self.grass_distance(),
            key(self.colorblind_name()),
            key(self.upscaler_name()),
            key(self.upscale_quality_name()),
            self.upscale_sharpness(),
            u8::from(self.dynamic_resolution),
            self.dynamic_resolution_fps().unwrap_or(0),
            u8::from(self.show_perf_overlay),
            u8::from(self.saber_marks),
            u8::from(self.blaster_marks),
            u8::from(self.saber_smear),
            u8::from(self.round_sabers),
            u8::from(self.hide_open_phase_walls),
            u8::from(self.dismemberment),
            u8::from(self.decapitation),
            u8::from(self.animated_deaths),
            self.dismemberment_rate(),
            u8::from(self.minspec_shaders),
            u8::from(self.npc_cloth_simulation),
            u8::from(self.conversation_cloth_simulation),
            u8::from(self.conversation_depth_of_field),
            u8::from(self.bending_grass),
            u8::from(self.cuttable_grass),
            u8::from(self.shoreline_foam),
            u8::from(self.more_effect_lights),
            u8::from(self.bolt_lights),
        )
    }

    /// Reads one `gameplay.txt` line's key and value. Returns false when the
    /// key is not a graphics setting. A bad value keeps the current one.
    pub fn read_line(&mut self, name: &str, value: &str) -> bool {
        let on = value == "1" || value.eq_ignore_ascii_case("true");
        let pick = |list: &[&str]| list.iter().position(|n| key(n) == key(value));
        match name {
            "graphics_preset" => {
                if let Some(i) = pick(&GRAPHICS_PRESETS) {
                    self.preset = i;
                }
            }
            "shadows" => self.shadows = on,
            "anti_aliasing" => {
                if let Some(i) = pick(&ANTI_ALIASING) {
                    self.anti_aliasing = i;
                }
            }
            "anisotropy" => {
                let names: Vec<&str> = ANISOTROPY.iter().map(|(n, _)| *n).collect();
                if let Some(i) = pick(&names) {
                    self.anisotropy = i;
                }
            }
            "shadow_map_size" => {
                if let Ok(v) = value.parse::<usize>() {
                    self.shadow_map_size = v;
                    self.shadow_map_size = self.shadow_map_size();
                }
            }
            "shadow_cascades" => {
                if let Ok(v) = value.parse::<usize>() {
                    self.shadow_cascades = v.clamp(1, MAX_SHADOW_CASCADES);
                }
            }
            "bloom" => self.bloom = on,
            "ambient_occlusion" => self.ambient_occlusion = on,
            "smooth_shadows" => self.smooth_shadows = on,
            "gamma" => {
                if let Ok(v) = value.parse::<f32>()
                    && v.is_finite()
                {
                    self.gamma = v.clamp(GAMMA_MIN, GAMMA_MAX);
                }
            }
            "view_distance" => {
                let names: Vec<&str> = VIEW_DISTANCE.iter().map(|(n, _)| *n).collect();
                if let Some(i) = pick(&names) {
                    self.view_distance = i;
                }
            }
            "ground_clutter" => self.ground_clutter = on,
            "grass_quality" => {
                let names: Vec<&str> = GRASS_QUALITY.iter().map(|(n, _)| *n).collect();
                if let Some(i) = pick(&names) {
                    self.grass_quality = i;
                }
            }
            "grass_distance" => {
                if let Ok(v) = value.parse::<f32>()
                    && v.is_finite()
                {
                    self.grass_distance =
                        (v.round() as u32).clamp(GRASS_DISTANCE_MIN, GRASS_DISTANCE_MAX);
                }
            }
            "colorblind" => {
                if let Some(i) = pick(&COLORBLIND) {
                    self.colorblind = i;
                }
            }
            "upscaler" => {
                if let Some(i) = pick(&UPSCALERS) {
                    self.upscaler = i;
                }
            }
            "upscale_quality" => {
                let names: Vec<&str> = UPSCALE_QUALITY.iter().map(|(n, _)| *n).collect();
                if let Some(i) = pick(&names) {
                    self.upscale_quality = i;
                }
            }
            "upscale_sharpness" => {
                if let Ok(v) = value.parse::<f32>()
                    && v.is_finite()
                {
                    self.upscale_sharpness = v.clamp(0.0, 1.0);
                }
            }
            "dynamic_resolution" => self.dynamic_resolution = on,
            "dynamic_resolution_fps" => {
                if let Ok(v) = value.parse::<f32>()
                    && v.is_finite()
                {
                    self.dynamic_resolution_fps = snap_dynamic_resolution_fps(v);
                }
            }
            "show_perf_overlay" => self.show_perf_overlay = on,
            "saber_marks" => self.saber_marks = on,
            "blaster_marks" => self.blaster_marks = on,
            "saber_smear" => self.saber_smear = on,
            "round_sabers" => self.round_sabers = on,
            "hide_open_phase_walls" => self.hide_open_phase_walls = on,
            "dismemberment" => self.dismemberment = on,
            "animated_deaths" => self.animated_deaths = on,
            "decapitation" => self.decapitation = on,
            "dismemberment_rate" => {
                if let Ok(v) = value.parse::<f32>()
                    && v.is_finite()
                {
                    self.dismemberment_rate =
                        (v.round() as u32).clamp(DISMEMBERMENT_RATE_MIN, DISMEMBERMENT_RATE_MAX);
                }
            }
            "minspec_shaders" => self.minspec_shaders = on,
            "npc_cloth_simulation" => self.npc_cloth_simulation = on,
            "conversation_cloth_simulation" => self.conversation_cloth_simulation = on,
            "conversation_depth_of_field" => self.conversation_depth_of_field = on,
            "bending_grass" => self.bending_grass = on,
            "cuttable_grass" => self.cuttable_grass = on,
            "shoreline_foam" => self.shoreline_foam = on,
            "more_effect_lights" => self.more_effect_lights = on,
            "bolt_lights" => self.bolt_lights = on,
            _ => return false,
        }
        true
    }
}

/// A name on screen as a settings word: lower case, spaces as underscores.
fn key(name: &str) -> String {
    name.trim().to_ascii_lowercase().replace(' ', "_")
}

/// Finds a choice by its name on screen, ignoring case.
pub fn index_of(list: &[&str], name: &str) -> Option<usize> {
    list.iter()
        .position(|n| n.eq_ignore_ascii_case(name.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphics_text_round_trips() {
        let g = Graphics {
            preset: PRESET_CUSTOM,
            shadows: false,
            anti_aliasing: 0,
            anisotropy: 2,
            shadow_map_size: 4096,
            shadow_cascades: 2,
            bloom: false,
            ambient_occlusion: false,
            smooth_shadows: false,
            gamma: 1.25,
            view_distance: 3,
            ground_clutter: false,
            grass_quality: 1,
            grass_distance: 90,
            colorblind: 2,
            upscaler: UPSCALER_DLSS,
            upscale_quality: 4,
            upscale_sharpness: 0.25,
            dynamic_resolution: true,
            dynamic_resolution_fps: 75,
            show_perf_overlay: true,
            saber_marks: false,
            blaster_marks: false,
            saber_smear: true,
            round_sabers: false,
            hide_open_phase_walls: true,
            dismemberment: true,
            decapitation: false,
            animated_deaths: false,
            dismemberment_rate: 80,
            minspec_shaders: true,
            npc_cloth_simulation: false,
            conversation_cloth_simulation: false,
            conversation_depth_of_field: false,
            bending_grass: true,
            cuttable_grass: true,
            shoreline_foam: true,
            more_effect_lights: true,
            bolt_lights: true,
        };
        let mut back = Graphics::default();
        for line in g.to_text().lines() {
            let (k, v) = line.split_once(' ').unwrap();
            assert!(back.read_line(k, v), "{line}");
        }
        assert_eq!(back, g);
    }

    #[test]
    fn the_five_enhancements_start_off_and_ignore_the_presets() {
        use crate::options::Gameplay;
        let all = |g: Graphics| {
            [
                g.bending_grass,
                g.cuttable_grass,
                g.shoreline_foam,
                g.more_effect_lights,
                g.bolt_lights,
            ]
        };
        assert_eq!(all(Graphics::default()), [false; 5]);
        // A file from before the options has none of their keys.
        let old = Gameplay::from_text("graphics_preset ultra\nbloom 1\n");
        assert_eq!(all(old.graphics), [false; 5]);

        // Each key sets its own option and no other.
        for (at, name) in [
            "bending_grass",
            "cuttable_grass",
            "shoreline_foam",
            "more_effect_lights",
            "bolt_lights",
        ]
        .into_iter()
        .enumerate()
        {
            let mut g = Graphics::default();
            assert!(g.read_line(name, "1"));
            let mut want = [false; 5];
            want[at] = true;
            assert_eq!(all(g), want, "{name}");
            assert!(g.read_line(name, "0"));
            assert_eq!(g, Graphics::default(), "{name}");
        }

        for on in [false, true] {
            let mut gp = Gameplay::default();
            gp.graphics.bending_grass = on;
            gp.graphics.cuttable_grass = on;
            gp.graphics.shoreline_foam = on;
            gp.graphics.more_effect_lights = on;
            gp.graphics.bolt_lights = on;
            for preset in 0..GRAPHICS_PRESETS.len() {
                gp.apply_graphics_preset(preset);
                assert_eq!(all(gp.graphics), [on; 5], "preset {preset}");
                assert_eq!(gp.graphics.preset, preset);
            }
        }
    }

    #[test]
    fn bad_values_keep_defaults_and_unknown_keys_are_refused() {
        let mut g = Graphics::default();
        assert!(g.read_line("anti_aliasing", "msaa"));
        assert!(g.read_line("gamma", "NaN"));
        assert!(g.read_line("shadow_cascades", "9"));
        assert!(g.read_line("upscaler", "xess"));
        assert!(g.read_line("upscale_quality", "extreme"));
        assert!(g.read_line("upscale_sharpness", "inf"));
        assert!(g.read_line("dismemberment_rate", "NaN"));
        assert_eq!(g.dismemberment_rate, DEFAULT_DISMEMBERMENT_RATE);
        assert!(g.read_line("dismemberment_rate", "900"));
        assert_eq!(g.dismemberment_rate, DISMEMBERMENT_RATE_MAX);
        assert!(!g.read_line("loadout", "trooper"));
        assert_eq!(g.anti_aliasing, DEFAULT_ANTI_ALIASING);
        assert_eq!(g.gamma, 1.0);
        assert_eq!(g.shadow_cascades, MAX_SHADOW_CASCADES);
        assert_eq!(g.upscaler, 0);
        assert_eq!(g.upscale_quality, DEFAULT_UPSCALE_QUALITY);
        assert_eq!(g.upscale_sharpness, DEFAULT_UPSCALE_SHARPNESS);
        assert!(g.read_line("upscaler", "fsr_1.0"));
        assert_eq!(g.upscaler, UPSCALER_FSR);
        // A target that is not a number keeps the current one.
        g.dynamic_resolution_fps = 60;
        for bad in ["fast", "NaN", "inf"] {
            assert!(g.read_line("dynamic_resolution_fps", bad));
            assert_eq!(g.dynamic_resolution_fps, 60, "{bad}");
        }
        assert!(g.read_line("dynamic_resolution", "maybe"));
        assert!(!g.dynamic_resolution);
    }

    #[test]
    fn dynamic_resolution_target_is_auto_or_20_to_240() {
        let mut g = Graphics::default();
        assert!(!g.dynamic_resolution);
        assert_eq!(g.dynamic_resolution_fps(), None);
        for (text, stored) in [
            ("-30", 0),
            ("0", 0),
            ("1", 0),
            ("9", 0),
            ("10", 20),
            ("19", 20),
            ("20", 20),
            ("59.6", 60),
            ("240", 240),
            ("9000", 240),
        ] {
            assert!(g.read_line("dynamic_resolution_fps", text));
            assert_eq!(g.dynamic_resolution_fps, stored, "{text}");
            assert_eq!(
                g.dynamic_resolution_fps(),
                (stored > 0).then_some(stored),
                "{text}"
            );
        }
        // The helper clamps a field that some code set directly.
        g.dynamic_resolution_fps = 5;
        assert_eq!(g.dynamic_resolution_fps(), Some(20));
        g.dynamic_resolution_fps = 999;
        assert_eq!(g.dynamic_resolution_fps(), Some(240));
    }

    #[test]
    fn dynamic_resolution_runs_only_with_fsr() {
        for upscaler in 0..UPSCALERS.len() {
            for on in [false, true] {
                let g = Graphics {
                    upscaler,
                    dynamic_resolution: on,
                    ..Graphics::default()
                };
                assert_eq!(
                    g.dynamic_resolution_active(),
                    on && upscaler == UPSCALER_FSR,
                    "upscaler {upscaler}, switch {on}"
                );
            }
        }
    }

    #[test]
    fn helpers_clamp_and_snap() {
        let g = Graphics {
            shadow_map_size: 1500,
            shadow_cascades: 0,
            ..Graphics::default()
        };
        assert_eq!(g.shadow_map_size(), 2048);
        assert_eq!(g.shadow_cascades(), 1);
        let off = Graphics {
            ground_clutter: false,
            ..Graphics::default()
        };
        assert_eq!(off.grass_density(), 0.0);
        assert_eq!(Graphics::default().grass_density(), 1.0);
        assert_eq!(Graphics::default().view_distance_metres(), 200.0);
    }
}
