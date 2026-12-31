//! OpenHero options mirrored into SWTOR's Preferences window and GUI profile XML helpers.

use std::sync::{Arc, OnceLock, RwLock};

use crate::Value;
use crate::game::{self, GameData};

/// Control kind and value bounds for a custom [`PreferencesWindow`] option.
#[derive(Debug, Clone, PartialEq)]
pub enum OptionControlKind {
    Bool {
        default_val: bool,
        current_val: bool,
    },
    Float {
        default_val: f64,
        current_val: f64,
        min_val: f64,
        max_val: f64,
        step: f64,
    },
    Enum {
        default_val: String,
        current_val: String,
        items: Vec<String>,
    },
}

/// One option entry on a custom [`PreferencesWindow`] page.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomOptionDef {
    pub id: String,
    pub name: String,
    pub tip: String,
    pub kind: OptionControlKind,
}

/// One custom page appended to `option_description_data`.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomOptionPage {
    pub tab: String,
    pub page: String,
    pub options: Vec<CustomOptionDef>,
}

/// Provider of custom [`PreferencesWindow`] pages and option change callbacks.
pub trait OptionPageProvider: Send + Sync {
    /// Option ID prefix owned by this provider (e.g. `"mymod_"`).
    fn id_prefix(&self) -> &str;

    /// Custom pages to append to `getsOptionDescriptionData`.
    fn pages(&self) -> Vec<CustomOptionPage>;

    /// Handle `cmdSetOptionValue` (`pre_change == false`) or
    /// `cmdOptionPreChangeCallback` (`pre_change == true`) for an option ID
    /// matching [`Self::id_prefix`]. Return `true` if handled.
    fn on_option_change(&self, pre_change: bool, id: &str, value: &Value) -> bool;
}

/// Registry of [`OptionPageProvider`]s for custom preference pages.
#[derive(Default)]
pub struct OptionPageRegistry {
    providers: Vec<Arc<dyn OptionPageProvider>>,
}

impl OptionPageRegistry {
    pub fn global() -> &'static RwLock<Self> {
        static REGISTRY: OnceLock<RwLock<OptionPageRegistry>> = OnceLock::new();
        REGISTRY.get_or_init(|| RwLock::new(OptionPageRegistry::default()))
    }

    pub fn register(&mut self, provider: Arc<dyn OptionPageProvider>) {
        self.providers.push(provider);
    }

    pub fn providers(&self) -> &[Arc<dyn OptionPageProvider>] {
        &self.providers
    }

    pub fn route_command(&self, command: &str, args: &[Value]) -> bool {
        let pre_change = match command {
            "cmdSetOptionValue" => false,
            "cmdOptionPreChangeCallback" => true,
            _ => return false,
        };
        let Some(Value::String(id)) = args.first() else {
            return false;
        };
        let value = args.get(1).unwrap_or(&Value::Null);
        for provider in &self.providers {
            if id.starts_with(provider.id_prefix())
                && provider.on_option_change(pre_change, id, value)
            {
                return true;
            }
        }
        false
    }
}

/// Register a custom [`OptionPageProvider`] in the global registry.
pub fn register_option_page_provider(provider: Arc<dyn OptionPageProvider>) {
    if let Ok(mut reg) = OptionPageRegistry::global().write() {
        reg.register(provider);
    }
}

/// Route `cmdSetOptionValue` / `cmdOptionPreChangeCallback` to a matching
/// [`OptionPageProvider`] by option ID prefix. Returns `true` if handled.
pub fn route_option_command(command: &str, args: &[Value]) -> bool {
    OptionPageRegistry::global()
        .read()
        .is_ok_and(|reg| reg.route_command(command, args))
}

/// Live OpenHero option values mirrored into SWTOR's `PreferencesWindow`
/// `OpenHero` tab.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenHeroOptions {
    pub hud_layout: String,
    pub hud_scale: f64,
    pub combat_style: String,
    pub loadouts: Vec<String>,
    pub loadout: String,
    pub disciplines: Vec<String>,
    pub discipline: String,
    pub player_models: Vec<String>,
    pub player_model: String,
    pub god_mode: bool,
    pub autoplay: bool,
    pub unlock_all_appearances: bool,
    pub require_class_trainer: bool,
    pub cloth_physics: bool,
    pub sim_pop: bool,
    pub show_perf_overlay: bool,
    /// The prop detail level's name, such as "High".
    pub prop_detail: String,
    /// The shadow quality preset's name, such as "Medium".
    pub shadow_quality: String,
    /// Directional shadow draw distance in metres (`40.0` to `500.0`).
    pub shadow_distance: f64,
    /// The Graphics page's other values, by their names on screen.
    pub graphics: GraphicsOptions,
    pub mouse_speed: f64,
    pub stick_speed: f64,
    pub dead_zone: f64,
    pub invert_y: bool,
    pub subtitles_above: bool,
    pub subtitle_scale: f64,
    pub subtitle_bg: f64,
    pub speaker_colour: String,
    pub cnv_sharpen: bool,
    pub char_upscale: bool,
    pub skin_normal_strength: String,
    pub nameplate_show_self: bool,
    pub nameplate_show_friendly_npcs: bool,
    pub nameplate_show_enemy_npcs: bool,
    pub nameplate_show_companion: bool,
    pub nameplate_always_show: bool,
    pub nameplate_scale_with_distance: bool,
    pub nameplate_friendly_health_bar: bool,
    pub nameplate_enemy_health_bar: bool,
    pub nameplate_health_only_damaged: bool,
}

impl Default for OpenHeroOptions {
    fn default() -> Self {
        Self {
            hud_layout: String::new(),
            hud_scale: 1.0,
            combat_style: "Classic".to_string(),
            loadouts: Vec::new(),
            loadout: "Jedi Knight".to_string(),
            disciplines: Vec::new(),
            discipline: String::new(),
            player_models: Vec::new(),
            player_model: String::new(),
            god_mode: false,
            autoplay: false,
            unlock_all_appearances: false,
            require_class_trainer: false,
            cloth_physics: true,
            sim_pop: false,
            show_perf_overlay: false,
            prop_detail: "High".to_string(),
            shadow_quality: "Medium".to_string(),
            shadow_distance: 140.0,
            graphics: GraphicsOptions::default(),
            mouse_speed: 1.0,
            stick_speed: 2.5,
            dead_zone: 0.15,
            invert_y: false,
            subtitles_above: true,
            subtitle_scale: 1.0,
            subtitle_bg: 0.0,
            speaker_colour: "gold".to_string(),
            cnv_sharpen: false,
            char_upscale: false,
            skin_normal_strength: "Off".to_string(),
            nameplate_show_self: false,
            nameplate_show_friendly_npcs: true,
            nameplate_show_enemy_npcs: true,
            nameplate_show_companion: true,
            nameplate_always_show: true,
            nameplate_scale_with_distance: true,
            nameplate_friendly_health_bar: false,
            nameplate_enemy_health_bar: true,
            nameplate_health_only_damaged: false,
        }
    }
}

/// The Graphics page's values as the Preferences window shows them.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphicsOptions {
    pub preset: String,
    pub window_mode: String,
    /// The resolution choices, such as "1920x1080", and the current one.
    pub resolutions: Vec<String>,
    pub resolution: String,
    pub vsync: bool,
    /// Frame rate limit; 0 means no limit.
    pub frame_limit: f64,
    pub gamma: f64,
    pub anti_aliasing: String,
    pub anisotropy: String,
    /// Directional shadow map size in pixels, as text, such as "2048".
    pub shadow_map_size: String,
    pub shadow_cascades: f64,
    pub bloom: bool,
    pub view_distance: String,
    pub ground_clutter: bool,
    pub grass_quality: String,
    pub grass_distance: f64,
    /// Lightsaber blades burn marks into walls, floors and characters.
    pub saber_marks: bool,
    /// Blaster bolts leave burns on the characters they hit.
    pub blaster_marks: bool,
    /// A fast swing of a lightsaber leaves a fan of light.
    pub saber_smear: bool,
    /// A lightsaber's blade is drawn round and not as flat planes.
    pub round_sabers: bool,
    /// A phase wall the player can walk through is not drawn.
    pub hide_open_phase_walls: bool,
    /// A lightsaber's killing blow can cut a part off an enemy.
    pub dismemberment: bool,
    pub decapitation: bool,
    /// A cut enemy starts its death animation before it goes limp.
    pub animated_deaths: bool,
    /// In percent of the killing blows.
    pub dismemberment_rate: f64,
    pub ambient_occlusion: bool,
    /// The sun's shadows have evenly blurred edges.
    pub smooth_shadows: bool,
    /// Characters and the world draw with the reduced shaders.
    pub minspec_shaders: bool,
    pub npc_cloth_simulation: bool,
    pub conversation_cloth_simulation: bool,
    pub conversation_depth_of_field: bool,
    /// Terrain grass leans away from characters near it.
    pub bending_grass: bool,
    /// Lightsaber swings cut terrain grass.
    pub cuttable_grass: bool,
    /// A thin line of foam follows the edge of the water.
    pub shoreline_foam: bool,
    /// Up to 24 effect lights shine at once instead of 10.
    pub more_effect_lights: bool,
    /// Each visible blaster bolt carries a small light in its own colour.
    pub bolt_lights: bool,
    pub colorblind: String,
    /// The upscaler's name, such as "FSR 1.0".
    pub upscaler: String,
    /// The upscaling quality mode's name, such as "Quality".
    pub upscale_quality: String,
    /// Sharpening after upscaling, 0 to 1.
    pub upscale_sharpness: f64,
    /// The 3D world's resolution changes by itself to hold a frame rate.
    pub dynamic_resolution: bool,
    /// Dynamic resolution's target in frames per second. 0 is Auto.
    pub dynamic_resolution_fps: f64,
    /// True when this graphics card can run DLSS.
    pub dlss_available: bool,
}

impl Default for GraphicsOptions {
    fn default() -> Self {
        Self {
            preset: "High".to_string(),
            window_mode: "Windowed".to_string(),
            resolutions: Vec::new(),
            resolution: String::new(),
            vsync: true,
            frame_limit: 0.0,
            gamma: 1.0,
            anti_aliasing: "High".to_string(),
            anisotropy: "16x".to_string(),
            shadow_map_size: "1024".to_string(),
            shadow_cascades: 4.0,
            bloom: true,
            view_distance: "High".to_string(),
            ground_clutter: true,
            grass_quality: "High".to_string(),
            grass_distance: 50.0,
            saber_marks: true,
            blaster_marks: true,
            saber_smear: false,
            round_sabers: false,
            hide_open_phase_walls: false,
            dismemberment: false,
            decapitation: true,
            animated_deaths: true,
            dismemberment_rate: f64::from(input::options::DEFAULT_DISMEMBERMENT_RATE),
            ambient_occlusion: true,
            smooth_shadows: true,
            minspec_shaders: false,
            npc_cloth_simulation: true,
            conversation_cloth_simulation: true,
            conversation_depth_of_field: true,
            bending_grass: false,
            cuttable_grass: false,
            shoreline_foam: false,
            more_effect_lights: false,
            bolt_lights: false,
            colorblind: "Off".to_string(),
            upscaler: "Off".to_string(),
            upscale_quality: "Quality".to_string(),
            upscale_sharpness: f64::from(input::options::DEFAULT_UPSCALE_SHARPNESS),
            dynamic_resolution: false,
            dynamic_resolution_fps: 0.0,
            dlss_available: false,
        }
    }
}

/// The page every Graphics option sits on.
const GRAPHICS_PAGE: &str = "Graphics";

fn record_common(kind: f64, page: &str, id: &str, name: &str, tip: &str) -> Vec<Value> {
    vec![
        Value::Number(kind),
        Value::String(id.to_string()),
        Value::String(name.to_string()),
        Value::String(page.to_string()),
        Value::String("OpenHero".to_string()),
        Value::String(tip.to_string()),
        Value::String(name.to_string()),
        Value::Null,
        Value::Null,
        Value::Bool(true),
        Value::Bool(true),
        Value::Number(0.0),
    ]
}

fn record_bool(id: &str, name: &str, tip: &str, default_val: bool, current: bool) -> Vec<Value> {
    let mut r = record_common(1.0, GRAPHICS_PAGE, id, name, tip);
    r.extend([
        Value::Bool(default_val),
        Value::Bool(current),
        Value::Bool(current),
    ]);
    r
}

#[allow(clippy::too_many_arguments)]
fn record_float(
    id: &str,
    name: &str,
    tip: &str,
    default_val: f64,
    current: f64,
    min: f64,
    max: f64,
    step: f64,
) -> Vec<Value> {
    let mut r = record_common(2.0, GRAPHICS_PAGE, id, name, tip);
    let current = current.clamp(min, max);
    r.extend([
        Value::Number(default_val),
        Value::Number(current),
        Value::Number(current),
        Value::Number(min),
        Value::Number(max),
        Value::Number(step),
    ]);
    r
}

fn record_enum(
    id: &str,
    name: &str,
    tip: &str,
    default_val: &str,
    current: &str,
    items: &[&str],
) -> Vec<Value> {
    let mut r = record_common(4.0, GRAPHICS_PAGE, id, name, tip);
    let current = if items.contains(&current) {
        current
    } else {
        default_val
    };
    r.extend([
        Value::String(default_val.to_string()),
        Value::String(current.to_string()),
        Value::String(current.to_string()),
        Value::Number(items.len() as f64),
    ]);
    r.extend(items.iter().map(|i| Value::String((*i).to_string())));
    r
}

/// Makes the window grey out a record's control unless every other option
/// named here has the value given. The window checks this again whenever an
/// option changes. It reads the ids from the record's eighth value and the
/// wanted values from its ninth, each joined with "@".
fn requires(mut record: Vec<Value>, needed: &[(&str, &str)]) -> Vec<Value> {
    if !needed.is_empty() {
        let (ids, values): (Vec<&str>, Vec<&str>) = needed.iter().copied().unzip();
        record[7] = Value::String(ids.join("@"));
        record[8] = Value::String(values.join("@"));
    }
    record
}

/// The Graphics page's option records, in the order the page lists them.
/// The names on screen and the first sentence of most tooltips are the
/// game's own text from its preferences string table.
pub(crate) fn graphics_records(opts: &OpenHeroOptions) -> Vec<Vec<Value>> {
    let g = &opts.graphics;
    let mut resolutions: Vec<&str> = g.resolutions.iter().map(String::as_str).collect();
    if resolutions.is_empty() {
        resolutions.push("1920x1080");
    }
    let default_resolution = resolutions[0];
    let fsr = input::options::UPSCALERS[input::options::UPSCALER_FSR];
    // Dynamic resolution replaces the upscaling quality only with FSR 1.0,
    // so the quality has no requirement with another upscaler.
    let quality_needs: &[(&str, &str)] = if g.upscaler == fsr {
        &[("openhero_dynamic_resolution", "false")]
    } else {
        &[]
    };
    vec![
        record_enum(
            "openhero_graphics_preset",
            "Graphics Quality Preset",
            "Adjust your graphics settings based on the selected preset quality. The preset sets anti-aliasing, texture anisotropy, the shadow options, bloom, view distance, prop detail and the grass options. Changing one of those by hand turns the preset to Custom.",
            "High",
            &g.preset,
            &input::options::GRAPHICS_PRESETS,
        ),
        record_enum(
            "openhero_window_mode",
            "Window Mode",
            "Specify your window mode.",
            "Windowed",
            &g.window_mode,
            &["Windowed", "Fullscreen (Windowed)", "Fullscreen"],
        ),
        record_enum(
            "openhero_resolution",
            "Resolution",
            "Specify your graphics resolution. The resolution applies in Windowed mode. The two fullscreen modes use the monitor's own resolution.",
            default_resolution,
            &g.resolution,
            &resolutions,
        ),
        record_bool(
            "openhero_vsync",
            "Vertical Sync",
            "Turn on or off vertical sync.",
            true,
            g.vsync,
        ),
        record_float(
            "openhero_frame_limit",
            "Frame Rate",
            "Adjust this value to change the frame rate. The game will not draw more frames per second than this value. At 0 the frame rate has no limit.",
            0.0,
            g.frame_limit,
            0.0,
            240.0,
            5.0,
        ),
        record_float(
            "openhero_gamma",
            "Full Screen Gamma",
            "Adjust gamma correction. A value above 1.0 brightens the picture's darker and middle tones, and a value below 1.0 darkens them. OpenHero applies the gamma in every window mode.",
            1.0,
            g.gamma,
            f64::from(input::options::GAMMA_MIN),
            f64::from(input::options::GAMMA_MAX),
            0.05,
        ),
        record_enum(
            "openhero_anti_aliasing",
            "Anti Aliasing",
            "Reduces aliasing at a cost to performance and memory. Lower AA settings will yield better system performance. OpenHero uses SMAA at the chosen level.",
            "High",
            &g.anti_aliasing,
            &input::options::ANTI_ALIASING,
        ),
        record_enum(
            "openhero_upscaler",
            "Upscaler",
            if g.dlss_available {
                "Draws the 3D world at a lower resolution and upscales it to the window, which raises the frame rate. FSR 1.0 is AMD's upscaler and runs on any graphics card. DLSS is NVIDIA's upscaler and also anti-aliases, so the Anti Aliasing option does nothing while DLSS is on. The interface is always drawn at full resolution."
            } else {
                "Draws the 3D world at a lower resolution and upscales it to the window, which raises the frame rate. FSR 1.0 is AMD's upscaler and runs on any graphics card. DLSS is NVIDIA's upscaler and needs an NVIDIA RTX graphics card with the Vulkan renderer on Linux. This computer cannot run DLSS, so choosing it uses FSR 1.0 instead. The interface is always drawn at full resolution."
            },
            "Off",
            &g.upscaler,
            &input::options::UPSCALERS,
        ),
        requires(
            record_enum(
                "openhero_upscale_quality",
                "Upscaling Quality",
                "Sets the resolution the upscaler draws the 3D world at. Native draws at 100% of the window's width and height, Quality at 67%, Balanced at 59%, Performance at 50% and Ultra Performance at 33%. A lower resolution runs faster but looks softer. At Native, DLSS only anti-aliases and FSR 1.0 only sharpens. This option is not used while Dynamic Resolution is on with FSR 1.0.",
                "Quality",
                &g.upscale_quality,
                &input::options::UPSCALE_QUALITY.map(|(n, _)| n),
            ),
            quality_needs,
        ),
        record_float(
            "openhero_upscale_sharpness",
            "Upscaling Sharpness",
            "Sets how strongly the picture is sharpened after upscaling, from 0 (no sharpening) to 1. It applies only while an upscaler is on.",
            f64::from(input::options::DEFAULT_UPSCALE_SHARPNESS),
            g.upscale_sharpness,
            0.0,
            1.0,
            0.05,
        ),
        requires(
            record_bool(
                "openhero_dynamic_resolution",
                "Dynamic Resolution",
                "Changes the resolution of the 3D world by itself to hold the target frame rate. The 3D world is drawn at 50% to 100% of the window's width and height, and FSR 1.0 stretches it to the window. This option needs FSR 1.0 as the upscaler. Upscaling Quality is not used while it is on. The interface is always drawn at full resolution.",
                false,
                g.dynamic_resolution,
            ),
            &[("openhero_upscaler", fsr)],
        ),
        requires(
            record_float(
                "openhero_dynamic_resolution_fps",
                "Target Frame Rate",
                "Sets the frame rate that Dynamic Resolution tries to hold, from 20 to 240 frames per second. At 0 the target is Auto. Auto uses the frame rate limit. It uses the display's refresh rate instead when there is no limit or the limit is higher than the refresh rate. A target above the frame rate limit counts as the limit. While Vertical Sync is set to On, a target above the display's refresh rate counts as the refresh rate. The Mailbox setting of Vertical Sync has no such cap for a target you choose. A value from 1 to 9 counts as 0, and a value from 10 to 19 counts as 20. This option works only while Dynamic Resolution is on with FSR 1.0.",
                0.0,
                g.dynamic_resolution_fps,
                0.0,
                f64::from(input::options::DYNAMIC_RESOLUTION_FPS_MAX),
                f64::from(input::options::DYNAMIC_RESOLUTION_FPS_STEP),
            ),
            &[
                ("openhero_upscaler", fsr),
                ("openhero_dynamic_resolution", "true"),
            ],
        ),
        record_enum(
            "openhero_anisotropy",
            "Texture Anisotropy",
            "Increases the visual quality of textures with a lot of noise, such as grates and fences. Reducing this will increase your performance. A change applies to textures loaded after it, so it takes full effect at the next area load.",
            "16x",
            &g.anisotropy,
            &input::options::ANISOTROPY.map(|(n, _)| n),
        ),
        record_enum(
            "openhero_shadow_quality",
            "Shadow Quality",
            "Specifies the quality of shadows. Off turns off every shadow, from the sun, the moons and lamps. Low uses 1 shadow-casting spot light near the player, Medium uses 2 and High uses 4. Choosing a quality also sets the shadow map resolution and cascades to that quality's own values.",
            "Medium",
            &opts.shadow_quality,
            &["Off", "Low", "Medium", "High"],
        ),
        record_enum(
            "openhero_shadow_map_size",
            "Shadow Map Resolution",
            "Increases the effective resolution of the shadows. Increasing this will improve quality but reduce performance.",
            "1024",
            &g.shadow_map_size,
            &["512", "1024", "2048", "4096"],
        ),
        record_float(
            "openhero_shadow_cascades",
            "Shadow Map Cascades",
            "Increases the number of shadow maps used by the shadow system, from 1 to 4. Increasing this will improve quality but reduce performance.",
            4.0,
            g.shadow_cascades,
            1.0,
            input::options::MAX_SHADOW_CASCADES as f64,
            1.0,
        ),
        record_float(
            "openhero_shadow_distance",
            "Shadow Distance",
            "Maximum directional shadow draw distance in metres (40 to 500). Shadows fade out smoothly near the edge.",
            140.0,
            opts.shadow_distance,
            40.0,
            500.0,
            10.0,
        ),
        record_bool(
            "openhero_bloom",
            "Bloom",
            "Intensity of light glow. Toggle off for a performance gain.",
            true,
            g.bloom,
        ),
        record_enum(
            "openhero_view_distance",
            "View Distance",
            "Increases the distance you can see. Placed props stop drawing at 100 metres on Low, 150 on Medium, 200 on High and 300 on Ultra. A longer distance than the area loaded with takes full effect at the next area load.",
            "High",
            &g.view_distance,
            &input::options::VIEW_DISTANCE.map(|(n, _)| n),
        ),
        record_enum(
            "openhero_prop_detail",
            "Prop Detail",
            "How many placed props an area draws at once: Low 3,000, Medium 6,000, High 10,000, Ultra every prop in draw distance. Lower it if busy areas run slowly.",
            "High",
            &opts.prop_detail,
            &["Low", "Medium", "High", "Ultra"],
        ),
        record_bool(
            "openhero_ground_clutter",
            "Ground Clutter",
            "Enable ground clutter rendering. When this is off, no grass is drawn on terrain.",
            true,
            g.ground_clutter,
        ),
        record_enum(
            "openhero_grass_quality",
            "Grass Quality",
            "Adjust the quality of displaying grass. Low draws 35% of the grass the area paints, Medium 65% and High all of it.",
            "High",
            &g.grass_quality,
            &input::options::GRASS_QUALITY.map(|(n, _)| n),
        ),
        record_float(
            "openhero_grass_distance",
            "Grass Render Distance",
            "Adjust the distance of how far grass will render, in metres (10 to 150).",
            f64::from(input::options::DEFAULT_GRASS_DISTANCE),
            g.grass_distance,
            f64::from(input::options::GRASS_DISTANCE_MIN),
            f64::from(input::options::GRASS_DISTANCE_MAX),
            5.0,
        ),
        record_bool(
            "openhero_saber_marks",
            "Lightsaber Marks",
            "A lightsaber blade burns a glowing mark into each wall and floor it touches, and into each character it touches during an attack. The marks disappear after 10 seconds. SWTOR does not have this effect.",
            true,
            g.saber_marks,
        ),
        record_bool(
            "openhero_blaster_marks",
            "Blaster Marks",
            "A blaster bolt that hits a character burns a small hole with a glowing rim into the body. A bolt that misses or is blocked leaves no mark. The marks disappear after 10 seconds. SWTOR does not have this effect.",
            true,
            g.blaster_marks,
        ),
        record_bool(
            "openhero_saber_smear",
            "Lightsaber Smear",
            "A lightsaber that is swung fast leaves a white fan of light with a rim in the blade's color, as in the films. The colored trails of basic lightsaber attacks are not drawn while this is on. SWTOR does not have this effect.",
            false,
            g.saber_smear,
        ),
        record_bool(
            "openhero_round_sabers",
            "Rounded Lightsaber Blades",
            "A lightsaber's blade is drawn as a round beam, so it does not look like a star from its tip. SWTOR draws a blade as several flat planes that cross.",
            false,
            g.round_sabers,
        ),
        record_bool(
            "openhero_hide_open_phase_walls",
            "Hide Open Phase Walls",
            "Hides the green wall at the entrance of a story area that you can enter. You can still walk in. The red wall of a closed area always shows. SWTOR always shows both walls.",
            false,
            g.hide_open_phase_walls,
        ),
        record_bool(
            "openhero_dismemberment",
            "Dismemberment",
            "A lightsaber's killing blow cuts the head, an arm, a leg or the body in two. Dismemberment Rate sets how often. Only ordinary enemies are cut. Bosses, companions and anyone who appears in a conversation or a cutscene stay whole. SWTOR does not have this effect.",
            false,
            g.dismemberment,
        ),
        record_float(
            "openhero_dismemberment_rate",
            "Dismemberment Rate",
            "Sets how many of a hundred killing blows with a lightsaber cut an enemy, from 1 to 100. It applies only while Dismemberment is on.",
            f64::from(input::options::DEFAULT_DISMEMBERMENT_RATE),
            g.dismemberment_rate,
            f64::from(input::options::DISMEMBERMENT_RATE_MIN),
            f64::from(input::options::DISMEMBERMENT_RATE_MAX),
            1.0,
        ),
        record_bool(
            "openhero_decapitation",
            "Decapitations",
            "Lets Dismemberment cut off heads. When this is off, the blow cuts an arm, a leg or the body in two instead.",
            true,
            g.decapitation,
        ),
        record_bool(
            "openhero_animated_deaths",
            "Animated Deaths",
            "An enemy that loses its head or an arm to Dismemberment starts its own death animation, and goes limp as it drops. When this is off, it goes limp at once. An enemy that is cut through a leg or the waist always goes limp at once.",
            true,
            g.animated_deaths,
        ),
        record_bool(
            "openhero_ambient_occlusion",
            "Ambient Occlusion",
            "Darkens corners, creases and the places where objects touch. The High, Very High and Ultra quality presets turn this on, and the Low and Medium presets turn it off. It has no effect while Simplified Shaders is on.",
            true,
            g.ambient_occlusion,
        ),
        record_bool(
            "openhero_smooth_shadows",
            "Smooth Shadow Edges",
            "The sun's shadows have evenly blurred edges. While this is off, the edges are grainy, as in SWTOR. It has no effect while Simplified Shaders is on.",
            true,
            g.smooth_shadows,
        ),
        record_bool(
            "openhero_minspec_shaders",
            "Simplified Shaders",
            "Draws characters and the world with simpler shaders, which raises the frame rate and lowers the picture quality. The Low quality preset turns this on, and the other presets turn it off.",
            false,
            g.minspec_shaders,
        ),
        record_bool(
            "openhero_npc_cloth_simulation",
            "NPC Cloth Physics",
            "Moves the hair and cloth of characters other than your own. It applies only while Hair & Cloth Physics is on.",
            true,
            g.npc_cloth_simulation,
        ),
        record_bool(
            "openhero_conversation_cloth_simulation",
            "Conversation Cloth Physics",
            "Moves hair and cloth during conversations. It applies only while Hair & Cloth Physics is on.",
            true,
            g.conversation_cloth_simulation,
        ),
        record_bool(
            "openhero_conversation_depth_of_field",
            "Conversation Depth of Field",
            "Blurs what the camera has out of focus during conversations, in the character creator and at character select. The quality presets do not change it.",
            true,
            g.conversation_depth_of_field,
        ),
        record_bool(
            "openhero_bending_grass",
            "Bending Grass",
            "Terrain grass leans away from characters near it and straightens after they pass. It applies only while Ground Clutter is on. SWTOR does not have this effect. The quality presets do not change it.",
            false,
            g.bending_grass,
        ),
        record_bool(
            "openhero_cuttable_grass",
            "Cuttable Grass",
            "Lightsaber swings cut terrain grass, and the clippings fly off. The grass grows back after about a minute. Bushes and flowers that are separate models stay whole. It applies only while Ground Clutter is on. SWTOR does not have this effect. The quality presets do not change it.",
            false,
            g.cuttable_grass,
        ),
        record_bool(
            "openhero_shoreline_foam",
            "Shoreline Foam",
            "A thin, pale line of foam follows the edge of the water along land, objects and characters. Lava and water that never moves have no foam. It costs more at the lowest shadow quality. SWTOR does not have this effect. The quality presets do not change it.",
            false,
            g.shoreline_foam,
        ),
        record_bool(
            "openhero_more_effect_lights",
            "More Effect Lights",
            "Up to 24 effect lights, such as those of lightsabers and explosions, light their surroundings at once. While this is off, the limit is 10. SWTOR does not have this option. The quality presets do not change it.",
            false,
            g.more_effect_lights,
        ),
        record_bool(
            "openhero_bolt_lights",
            "Blaster Bolt Lights",
            "Each visible blaster bolt carries a small light in its own color. Bolt lights count towards the limit on effect lights, and the lights of lightsabers and abilities go first. SWTOR does not have this effect. The quality presets do not change it.",
            false,
            g.bolt_lights,
        ),
        record_enum(
            "openhero_colorblind",
            "Colorblind",
            "Protanopia applies a color vision deficiency filter for red light across the 3D game world. Deuteranopia applies one for green light, and Tritanopia one for blue light. OpenHero filters the 3D world only, not the interface.",
            "Off",
            &g.colorblind,
            &input::options::COLORBLIND,
        ),
    ]
}

/// Builds the flat option stream for `PreferencesWindow.parseOptionData`,
/// injecting an `OpenHero` tab with our testing controls.
pub(crate) fn option_description_data(game: &GameData, opts: &OpenHeroOptions) -> Value {
    option_description_data_with_root(game.install_root().as_deref(), opts)
}

pub(crate) fn option_description_data_with_root(
    install_root: Option<&std::path::Path>,
    opts: &OpenHeroOptions,
) -> Value {
    let mut layouts = vec!["Default".to_string()];
    let mut active_layout = "Default".to_string();
    if let Some(root) = install_root {
        let (profiles, current) = game::discover_profiles(root);
        for p in &profiles {
            layouts.push(p.name.clone());
        }
        if !opts.hud_layout.is_empty() && layouts.iter().any(|n| n == &opts.hud_layout) {
            active_layout = opts.hud_layout.clone();
        } else if let Some(cur) = current
            && layouts.iter().any(|n| n == &cur)
        {
            active_layout = cur;
        }
    }

    let mut out: Vec<Value> = vec![Value::Number(0.0)];
    let mut count = 0usize;
    let push_common = |out: &mut Vec<Value>,
                       count: &mut usize,
                       kind: f64,
                       page: &str,
                       id: &str,
                       name: &str,
                       tip: &str| {
        *count += 1;
        out.push(Value::Number(kind));
        out.push(Value::String(id.to_string()));
        out.push(Value::String(name.to_string()));
        out.push(Value::String(page.to_string()));
        out.push(Value::String("OpenHero".to_string()));
        out.push(Value::String(tip.to_string()));
        out.push(Value::String(name.to_string()));
        out.push(Value::Null);
        out.push(Value::Null);
        out.push(Value::Bool(true));
        out.push(Value::Bool(true));
        out.push(Value::Number(0.0));
    };
    let push_bool = |out: &mut Vec<Value>,
                     count: &mut usize,
                     page: &str,
                     id: &str,
                     name: &str,
                     tip: &str,
                     default_val: bool,
                     current_val: bool| {
        push_common(out, count, 1.0, page, id, name, tip);
        out.push(Value::Bool(default_val));
        out.push(Value::Bool(current_val));
        out.push(Value::Bool(current_val));
    };
    let push_float = |out: &mut Vec<Value>,
                      count: &mut usize,
                      page: &str,
                      id: &str,
                      name: &str,
                      tip: &str,
                      default_val: f64,
                      current_val: f64,
                      min_val: f64,
                      max_val: f64,
                      step: f64| {
        push_common(out, count, 2.0, page, id, name, tip);
        out.push(Value::Number(default_val));
        out.push(Value::Number(current_val));
        out.push(Value::Number(current_val));
        out.push(Value::Number(min_val));
        out.push(Value::Number(max_val));
        out.push(Value::Number(step));
    };
    let push_enum = |out: &mut Vec<Value>,
                     count: &mut usize,
                     page: &str,
                     id: &str,
                     name: &str,
                     tip: &str,
                     default_val: &str,
                     current_val: &str,
                     items: &[&str]| {
        push_common(out, count, 4.0, page, id, name, tip);
        out.push(Value::String(default_val.to_string()));
        out.push(Value::String(current_val.to_string()));
        out.push(Value::String(current_val.to_string()));
        out.push(Value::Number(items.len() as f64));
        for item in items {
            out.push(Value::String((*item).to_string()));
        }
    };

    // Testing page
    let layout_refs: Vec<&str> = layouts.iter().map(String::as_str).collect();
    push_enum(
        &mut out,
        &mut count,
        "Testing",
        "openhero_hud_layout",
        "HUD Layout",
        "Switch between Default and your saved SWTOR GUIProfiles XMLs.",
        "Default",
        &active_layout,
        &layout_refs,
    );
    push_float(
        &mut out,
        &mut count,
        "Testing",
        "openhero_hud_scale",
        "HUD Scale",
        "GlobalScale for the SWTOR HUD (0.50 to 1.50).",
        1.0,
        opts.hud_scale.clamp(0.5, 1.5),
        0.5,
        1.5,
        0.05,
    );
    push_enum(
        &mut out,
        &mut count,
        "Testing",
        "openhero_combat_style",
        "Combat Style",
        "Classic SWTOR combat, or the opt-in Action or Tactical style. Tactical can pause a fight and line up actions.",
        "Classic",
        &opts.combat_style,
        &["Classic", "Action", "Tactical"],
    );
    let default_loadouts = [
        "Jedi Knight",
        "Trooper",
        "Sith Warrior",
        "Bounty Hunter",
        "Jedi Consular",
        "Smuggler",
        "Sith Inquisitor",
        "Imperial Agent",
    ];
    let loadout_refs: Vec<&str> = if opts.loadouts.is_empty() {
        default_loadouts.to_vec()
    } else {
        opts.loadouts.iter().map(String::as_str).collect()
    };
    let default_loadout = loadout_refs.first().copied().unwrap_or("Jedi Knight");
    let cur_loadout = if loadout_refs.iter().any(|l| *l == opts.loadout) {
        opts.loadout.as_str()
    } else {
        default_loadout
    };
    push_enum(
        &mut out,
        &mut count,
        "Testing",
        "openhero_loadout",
        "Class Loadout",
        "Switch the player's class weapon and ability bar.",
        default_loadout,
        cur_loadout,
        &loadout_refs,
    );
    if !opts.disciplines.is_empty() {
        let disc_refs: Vec<&str> = opts.disciplines.iter().map(String::as_str).collect();
        let cur_disc = if opts.disciplines.iter().any(|d| d == &opts.discipline) {
            opts.discipline.as_str()
        } else {
            disc_refs[0]
        };
        push_enum(
            &mut out,
            &mut count,
            "Testing",
            "openhero_discipline",
            "Discipline",
            "Switch the player's discipline and advanced class.",
            disc_refs[0],
            cur_disc,
            &disc_refs,
        );
    }
    if !opts.player_models.is_empty() {
        let model_refs: Vec<&str> = opts.player_models.iter().map(String::as_str).collect();
        let cur_model = if opts.player_models.iter().any(|m| m == &opts.player_model) {
            opts.player_model.as_str()
        } else {
            model_refs[0]
        };
        push_enum(
            &mut out,
            &mut count,
            "Testing",
            "openhero_player_model",
            "Player Model",
            "Switch the player character body model.",
            model_refs[0],
            cur_model,
            &model_refs,
        );
    }
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_god_mode",
        "God Mode",
        "Player takes no damage in combat.",
        false,
        opts.god_mode,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_autoplay",
        "Autoplay",
        "Simple AI fights on the player's behalf.",
        false,
        opts.autoplay,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_unlock_all_appearances",
        "Unlock All Appearances",
        "Every armor and weapon style can be used in the Wardrobe, collected or not.",
        false,
        opts.unlock_all_appearances,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_require_class_trainer",
        "Require Class Trainer",
        "Buy new abilities from a class trainer instead of auto-granting them on level-up.",
        false,
        opts.require_class_trainer,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_cloth_physics",
        "Hair and Cloth Physics",
        "Move hair, skirts, and robes with physics.",
        true,
        opts.cloth_physics,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_sim_pop",
        "Simulated Population",
        "Populate hub areas with wandering simulated civilian characters.",
        false,
        opts.sim_pop,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_perf_overlay",
        "Performance Overlay",
        "Show on-screen FPS, frame time, CPU, memory, and GPU usage (Ctrl+Shift+F).",
        false,
        opts.show_perf_overlay,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_char_creator",
        "Open Character Creator",
        "Close preferences and open the character creator screen.",
        false,
        false,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_spawn_enemy",
        "Spawn an Enemy",
        "Close preferences and open the enemy spawner list.",
        false,
        false,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_remove_enemies",
        "Remove All Enemies",
        "Remove every spawned enemy from the area.",
        false,
        false,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_map_picker",
        "Map Picker",
        "Close preferences and open the area and taxi spawn picker.",
        false,
        false,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_test_area",
        "Bounty Hunter Ship (Restart)",
        "Restart in the Bounty Hunter ship interior test area.",
        false,
        false,
    );
    push_enum(
        &mut out,
        &mut count,
        "Testing",
        "openhero_story_class",
        "Class Story (Restart)",
        "Pick a class to restart as a new character of it and play its intro, as the game does: on its starting world, beside the character its intro script brings. The log then names each mission step and the mission the story hands on to next.",
        "-",
        "-",
        &[
            "-",
            "Jedi Knight",
            "Jedi Consular",
            "Trooper",
            "Smuggler",
            "Sith Warrior",
            "Sith Inquisitor",
            "Bounty Hunter",
            "Imperial Agent",
        ],
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_reset_controls",
        "Reset Controls to Defaults",
        "Restore keyboard and gamepad bindings to defaults.",
        false,
        false,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "OpenHero_Testing_GrantStarterCompanion",
        "Grant Starter Companion",
        "Unlock and summon the starter companion for your current class story.",
        false,
        false,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_restart_esseles",
        "Restart The Esseles",
        "Forget all progress in the Esseles, take its mission afresh and load it from the start.",
        false,
        false,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_restart_black_talon",
        "Restart The Black Talon",
        "Forget all progress in the Black Talon, take its mission afresh and load it from the start.",
        false,
        false,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_restart_assault_on_tython",
        "Restart Assault on Tython",
        "Forget all progress in Assault on Tython, take your faction's mission afresh and load it from the start.",
        false,
        false,
    );
    push_bool(
        &mut out,
        &mut count,
        "Testing",
        "openhero_wipe_flashpoints",
        "Wipe Flashpoint Progress",
        "Forget all progress in the Esseles, the Black Talon and Assault on Tython and stay where you are, to test boarding them for the first time.",
        false,
        false,
    );

    // Graphics page
    for record in graphics_records(opts) {
        count += 1;
        out.extend(record);
    }

    // Camera & Controls page
    push_float(
        &mut out,
        &mut count,
        "Camera & Controls",
        "openhero_mouse_speed",
        "Mouse Sensitivity",
        "Mouse look sensitivity (0.1 to 5.0).",
        1.0,
        opts.mouse_speed.clamp(0.1, 5.0),
        0.1,
        5.0,
        0.1,
    );
    push_float(
        &mut out,
        &mut count,
        "Camera & Controls",
        "openhero_stick_speed",
        "Stick Look Speed",
        "Gamepad right-stick look speed (0.5 to 8.0).",
        2.5,
        opts.stick_speed.clamp(0.5, 8.0),
        0.5,
        8.0,
        0.25,
    );
    push_float(
        &mut out,
        &mut count,
        "Camera & Controls",
        "openhero_dead_zone",
        "Stick Dead Zone",
        "Gamepad stick dead zone (0.0 to 0.5).",
        0.15,
        opts.dead_zone.clamp(0.0, 0.5),
        0.0,
        0.5,
        0.01,
    );
    push_bool(
        &mut out,
        &mut count,
        "Camera & Controls",
        "openhero_invert_y",
        "Invert Look Y",
        "Invert vertical camera look.",
        false,
        opts.invert_y,
    );

    // Subtitles & Visuals page
    push_bool(
        &mut out,
        &mut count,
        "Subtitles & Visuals",
        "openhero_subtitles_above",
        "Subtitles Above Wheel",
        "Show conversation subtitles above the reply wheel.",
        true,
        opts.subtitles_above,
    );
    push_float(
        &mut out,
        &mut count,
        "Subtitles & Visuals",
        "openhero_subtitle_size",
        "Subtitle Size",
        "Conversation subtitle text scale (0.8 to 1.6).",
        1.0,
        opts.subtitle_scale.clamp(0.8, 1.6),
        0.8,
        1.6,
        0.1,
    );
    push_float(
        &mut out,
        &mut count,
        "Subtitles & Visuals",
        "openhero_subtitle_bg",
        "Subtitle Background",
        "Opacity of the subtitle backing (0.0 to 0.8).",
        0.0,
        opts.subtitle_bg.clamp(0.0, 0.8),
        0.0,
        0.8,
        0.05,
    );
    push_enum(
        &mut out,
        &mut count,
        "Subtitles & Visuals",
        "openhero_speaker_colour",
        "Speaker Colour",
        "Colour used for the speaker name in subtitles.",
        "gold",
        &opts.speaker_colour,
        &["gold", "white", "cyan", "amber"],
    );
    push_bool(
        &mut out,
        &mut count,
        "Subtitles & Visuals",
        "openhero_cnv_sharpen",
        "Conversation Sharpen",
        "Apply contrast adaptive sharpening during conversations.",
        false,
        opts.cnv_sharpen,
    );
    push_bool(
        &mut out,
        &mut count,
        "Subtitles & Visuals",
        "openhero_char_upscale",
        "Character 2x Upscale",
        "CPU-side 2x character texture upscaling.",
        false,
        opts.char_upscale,
    );
    push_enum(
        &mut out,
        &mut count,
        "Subtitles & Visuals",
        "openhero_skin_normal_strength",
        "Skin Normal Strength",
        "Amplifies character skin normal map detail (Off, 2x, 4x).",
        "Off",
        &opts.skin_normal_strength,
        &["Off", "2x", "4x"],
    );

    // Nameplates page (matches retail SWTOR nameplate visibility options)
    push_bool(
        &mut out,
        &mut count,
        "Nameplates",
        "openhero_np_show_self",
        "Nameplate on Self",
        "Display your own nameplate above your character.",
        false,
        opts.nameplate_show_self,
    );
    push_bool(
        &mut out,
        &mut count,
        "Nameplates",
        "openhero_np_show_friendly_npcs",
        "Friendly NPC Nameplates",
        "Display nameplates above friendly non-player characters.",
        true,
        opts.nameplate_show_friendly_npcs,
    );
    push_bool(
        &mut out,
        &mut count,
        "Nameplates",
        "openhero_np_show_enemy_npcs",
        "Enemy NPC Nameplates",
        "Display nameplates above hostile and neutral enemy characters.",
        true,
        opts.nameplate_show_enemy_npcs,
    );
    push_bool(
        &mut out,
        &mut count,
        "Nameplates",
        "openhero_np_show_companion",
        "Companion Nameplate",
        "Display the nameplate above your active companion.",
        true,
        opts.nameplate_show_companion,
    );
    push_bool(
        &mut out,
        &mut count,
        "Nameplates",
        "openhero_np_always_show",
        "Always Show Nameplates",
        "When off, nameplates show only for your current target, damaged units, or units in combat.",
        true,
        opts.nameplate_always_show,
    );
    push_bool(
        &mut out,
        &mut count,
        "Nameplates",
        "openhero_np_scale_distance",
        "Scale Nameplates with Distance",
        "Scale nameplate size based on distance from the camera.",
        true,
        opts.nameplate_scale_with_distance,
    );
    push_bool(
        &mut out,
        &mut count,
        "Nameplates",
        "openhero_np_friendly_health",
        "Health Bar on Friendly NPCs",
        "Show health bars on friendly NPC, companion, and self nameplates.",
        false,
        opts.nameplate_friendly_health_bar,
    );
    push_bool(
        &mut out,
        &mut count,
        "Nameplates",
        "openhero_np_enemy_health",
        "Health Bar on Enemy NPCs",
        "Show health bars on enemy NPC nameplates.",
        true,
        opts.nameplate_enemy_health_bar,
    );
    push_bool(
        &mut out,
        &mut count,
        "Nameplates",
        "openhero_np_health_only_damaged",
        "Health Bar Only When Damaged",
        "Hide nameplate health bars while a unit is at full health.",
        false,
        opts.nameplate_health_only_damaged,
    );

    // Menubar page (docked Bevy drag-and-drop panel covers this area)
    push_bool(
        &mut out,
        &mut count,
        "Menubar",
        "openhero_menubar_placeholder",
        "Menubar Customizer",
        "Customize top menubar icons and dropdown items.",
        false,
        false,
    );

    if let Ok(reg) = OptionPageRegistry::global().read() {
        for provider in reg.providers() {
            for page in provider.pages() {
                for opt in &page.options {
                    let kind = match &opt.kind {
                        OptionControlKind::Bool { .. } => 1.0,
                        OptionControlKind::Float { .. } => 2.0,
                        OptionControlKind::Enum { .. } => 4.0,
                    };
                    count += 1;
                    out.push(Value::Number(kind));
                    out.push(Value::String(opt.id.clone()));
                    out.push(Value::String(opt.name.clone()));
                    out.push(Value::String(page.page.clone()));
                    out.push(Value::String(page.tab.clone()));
                    out.push(Value::String(opt.tip.clone()));
                    out.push(Value::String(opt.name.clone()));
                    out.push(Value::Null);
                    out.push(Value::Null);
                    out.push(Value::Bool(true));
                    out.push(Value::Bool(true));
                    out.push(Value::Number(0.0));
                    match &opt.kind {
                        OptionControlKind::Bool {
                            default_val,
                            current_val,
                        } => {
                            out.push(Value::Bool(*default_val));
                            out.push(Value::Bool(*current_val));
                            out.push(Value::Bool(*current_val));
                        }
                        OptionControlKind::Float {
                            default_val,
                            current_val,
                            min_val,
                            max_val,
                            step,
                        } => {
                            out.push(Value::Number(*default_val));
                            out.push(Value::Number(*current_val));
                            out.push(Value::Number(*current_val));
                            out.push(Value::Number(*min_val));
                            out.push(Value::Number(*max_val));
                            out.push(Value::Number(*step));
                        }
                        OptionControlKind::Enum {
                            default_val,
                            current_val,
                            items,
                        } => {
                            out.push(Value::String(default_val.clone()));
                            out.push(Value::String(current_val.clone()));
                            out.push(Value::String(current_val.clone()));
                            out.push(Value::Number(items.len() as f64));
                            for item in items {
                                out.push(Value::String(item.clone()));
                            }
                        }
                    }
                }
            }
        }
    }

    out[0] = Value::Number(count as f64);
    Value::List(out)
}

/// Reads `OPENHERO_PROFILE` if set, otherwise the active `GUI_Current_Profile`
/// from SWTOR's `GUIProfiles` folder.
pub(crate) fn initial_profile_xml(game: &GameData) -> Option<String> {
    if let Ok(path) = std::env::var("OPENHERO_PROFILE")
        && let Ok(xml) = std::fs::read_to_string(&path)
    {
        return Some(xml);
    }
    let root = game.install_root()?;
    let (profiles, current) = game::discover_profiles(&root);
    let current = current?;
    let found = profiles.into_iter().find(|p| p.name == current)?;
    std::fs::read_to_string(&found.path).ok()
}

/// Directory where OpenHero stores saved SWTOR GUI profile XMLs.
pub(crate) fn user_profiles_dir() -> std::path::PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("openhero").join("GUIProfiles")
}

/// Locate a user-saved GUI profile XML in OpenHero's config folder or SWTOR's
/// discovered `\settings\GUIProfiles\` directory.
pub(crate) fn find_user_profile_path(game: &GameData, name: &str) -> Option<std::path::PathBuf> {
    let stem = name
        .trim()
        .strip_suffix(".xml")
        .or_else(|| name.trim().strip_suffix(".XML"))
        .unwrap_or(name.trim());
    let own = user_profiles_dir().join(format!("{stem}.xml"));
    if own.exists() {
        return Some(own);
    }
    if let Some(root) = game.install_root()
        && let Some(settings) = game::find_swtor_settings_dir(&root)
    {
        let swtor = settings.join("GUIProfiles").join(format!("{stem}.xml"));
        if swtor.exists() {
            return Some(swtor);
        }
    }
    None
}

fn xml_escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

/// Serialize modified `(bucket, option) -> value` pairs into SWTOR's GUIProfile XML format.
pub(crate) fn serialize_profile_xml(
    edits: &std::collections::BTreeMap<(String, String), String>,
    version: u32,
) -> String {
    let mut by_bucket: std::collections::BTreeMap<&str, Vec<(&str, &str)>> =
        std::collections::BTreeMap::new();
    for ((bucket, opt), val) in edits {
        by_bucket
            .entry(bucket.as_str())
            .or_default()
            .push((opt.as_str(), val.as_str()));
    }
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>\n<GUIProfile Version=\"{version}\">\n"
    );
    for (bucket, opts) in by_bucket {
        out.push_str(&format!("  <{bucket}>\n"));
        for (opt, val) in opts {
            let (ty, serialized) = if val == "true" {
                ("2", "1".to_string())
            } else if val == "false" {
                ("2", "0".to_string())
            } else if val.parse::<i64>().is_ok() {
                ("1", val.to_string())
            } else if val.parse::<f64>().is_ok() {
                ("3", val.to_string())
            } else {
                ("4", xml_escape_attr(val))
            };
            out.push_str(&format!(
                "    <{opt} Type=\"{ty}\" Value=\"{serialized}\" />\n"
            ));
        }
        out.push_str(&format!("  </{bucket}>\n"));
    }
    out.push_str("</GUIProfile>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphics_page_includes_the_shader_and_cloth_switches() {
        let mut opts = OpenHeroOptions::default();
        opts.graphics.minspec_shaders = true;
        opts.graphics.conversation_cloth_simulation = false;
        opts.graphics.conversation_depth_of_field = false;
        opts.graphics.bending_grass = true;
        opts.graphics.more_effect_lights = true;
        let records = graphics_records(&opts);
        for (id, default_val, current) in [
            ("openhero_minspec_shaders", false, true),
            ("openhero_ambient_occlusion", true, true),
            ("openhero_smooth_shadows", true, true),
            ("openhero_npc_cloth_simulation", true, true),
            ("openhero_conversation_cloth_simulation", true, false),
            ("openhero_conversation_depth_of_field", true, false),
            ("openhero_bending_grass", false, true),
            ("openhero_cuttable_grass", false, false),
            ("openhero_shoreline_foam", false, false),
            ("openhero_more_effect_lights", false, true),
            ("openhero_bolt_lights", false, false),
        ] {
            let record = records
                .iter()
                .find(|r| r.get(1) == Some(&Value::String(id.to_string())))
                .unwrap_or_else(|| panic!("{id} must be on the Graphics page"));
            assert_eq!(
                &record[record.len() - 3..],
                &[
                    Value::Bool(default_val),
                    Value::Bool(current),
                    Value::Bool(current)
                ],
                "{id}"
            );
        }
    }

    #[test]
    fn dynamic_resolution_follows_the_upscaler_and_names_what_it_needs() {
        let text = |s: &str| Value::String(s.to_string());
        let mut opts = OpenHeroOptions::default();
        opts.graphics.upscaler = "FSR 1.0".to_string();
        opts.graphics.dynamic_resolution = true;
        opts.graphics.dynamic_resolution_fps = 60.0;
        let records = graphics_records(&opts);
        let at = |id: &str| {
            records
                .iter()
                .position(|r| r[1] == text(id))
                .unwrap_or_else(|| panic!("{id} must be on the Graphics page"))
        };
        let sharpness = at("openhero_upscale_sharpness");
        assert_eq!(at("openhero_dynamic_resolution"), sharpness + 1);
        assert_eq!(at("openhero_dynamic_resolution_fps"), sharpness + 2);

        let switch = &records[sharpness + 1];
        assert_eq!(switch[2], text("Dynamic Resolution"));
        assert_eq!(switch[7..9], [text("openhero_upscaler"), text("FSR 1.0")]);
        assert_eq!(
            switch[12..],
            [Value::Bool(false), Value::Bool(true), Value::Bool(true)]
        );

        let target = &records[sharpness + 2];
        assert_eq!(target[2], text("Target Frame Rate"));
        assert_eq!(
            target[7..9],
            [
                text("openhero_upscaler@openhero_dynamic_resolution"),
                text("FSR 1.0@true")
            ]
        );
        assert_eq!(
            target[12..],
            [0.0, 60.0, 60.0, 0.0, 240.0, 5.0].map(Value::Number)
        );

        // Dynamic resolution greys out the quality with FSR 1.0 only.
        let quality = at("openhero_upscale_quality");
        assert_eq!(
            records[quality][7..9],
            [text("openhero_dynamic_resolution"), text("false")]
        );
        opts.graphics.upscaler = "DLSS".to_string();
        assert_eq!(
            graphics_records(&opts)[quality][7..9],
            [Value::Null, Value::Null]
        );
    }

    #[test]
    fn graphics_page_includes_shadow_quality_enum_option() {
        let defaults = OpenHeroOptions::default();
        assert_eq!(defaults.shadow_quality, "Medium");

        let opts = OpenHeroOptions {
            shadow_quality: "High".to_string(),
            ..defaults
        };
        let Value::List(stream) = option_description_data_with_root(None, &opts) else {
            panic!("option_description_data must return a Value::List");
        };
        let Value::Number(declared_count) = stream[0] else {
            panic!("first element must be the option count");
        };

        let mut i = 1usize;
        let mut parsed_count = 0usize;
        let mut found = None;
        while i < stream.len() {
            let Value::Number(kind) = stream[i] else {
                panic!("expected option kind at index {i}");
            };
            let Value::String(ref id) = stream[i + 1] else {
                panic!("expected option id at index {}", i + 1);
            };
            let Value::String(ref name) = stream[i + 2] else {
                panic!("expected option name at index {}", i + 2);
            };
            let Value::String(ref page) = stream[i + 3] else {
                panic!("expected option page at index {}", i + 3);
            };
            let base = i + 12;
            match kind as u32 {
                1 => i = base + 3,
                2 => i = base + 6,
                4 => {
                    let Value::String(ref default_val) = stream[base] else {
                        panic!("expected enum default at index {base}");
                    };
                    let Value::String(ref current_val) = stream[base + 1] else {
                        panic!("expected enum current at index {}", base + 1);
                    };
                    let Value::Number(item_count) = stream[base + 3] else {
                        panic!("expected enum item count at index {}", base + 3);
                    };
                    let item_count = item_count as usize;
                    let mut items = Vec::with_capacity(item_count);
                    for k in 0..item_count {
                        let Value::String(ref item) = stream[base + 4 + k] else {
                            panic!("expected enum item at index {}", base + 4 + k);
                        };
                        items.push(item.clone());
                    }
                    if id == "openhero_shadow_quality" {
                        found = Some((
                            name.clone(),
                            page.clone(),
                            default_val.clone(),
                            current_val.clone(),
                            items,
                        ));
                    }
                    i = base + 4 + item_count;
                }
                other => panic!("unexpected option kind {other}"),
            }
            parsed_count += 1;
        }
        assert_eq!(parsed_count, declared_count as usize);

        let (name, page, default_val, current_val, items) =
            found.expect("openhero_shadow_quality must be emitted");
        assert_eq!(name, "Shadow Quality");
        assert_eq!(page, "Graphics");
        assert_eq!(default_val, "Medium");
        assert_eq!(current_val, "High");
        assert_eq!(items, vec!["Off", "Low", "Medium", "High"]);
    }

    #[test]
    fn option_description_data_emits_require_class_trainer_bool() {
        let opts = OpenHeroOptions {
            require_class_trainer: true,
            ..OpenHeroOptions::default()
        };
        let Value::List(stream) = option_description_data_with_root(None, &opts) else {
            panic!("option_description_data_with_root must return a Value::List");
        };

        let mut i = 1usize;
        let mut found = None;
        while i < stream.len() {
            let Value::Number(kind) = stream[i] else {
                panic!("expected option kind at index {i}");
            };
            let Value::String(ref id) = stream[i + 1] else {
                panic!("expected option id at index {}", i + 1);
            };
            let Value::String(ref name) = stream[i + 2] else {
                panic!("expected option name at index {}", i + 2);
            };
            let Value::String(ref page) = stream[i + 3] else {
                panic!("expected option page at index {}", i + 3);
            };
            let base = i + 12;
            match kind as u32 {
                1 => {
                    if id == "openhero_require_class_trainer" {
                        let Value::Bool(default_val) = stream[base] else {
                            panic!("expected bool default");
                        };
                        let Value::Bool(current_val) = stream[base + 1] else {
                            panic!("expected bool current");
                        };
                        found = Some((name.clone(), page.clone(), default_val, current_val));
                    }
                    i = base + 3;
                }
                2 => i = base + 6,
                4 => {
                    let Value::Number(item_count) = stream[base + 3] else {
                        panic!("expected enum item count");
                    };
                    i = base + 4 + item_count as usize;
                }
                other => panic!("unexpected option kind {other}"),
            }
        }

        let (name, page, default_val, current_val) =
            found.expect("openhero_require_class_trainer must be emitted");
        assert_eq!(name, "Require Class Trainer");
        assert_eq!(page, "Testing");
        assert!(!default_val);
        assert!(current_val);
    }
}
