//! A particle file (`.prt`), read the way the client reads it.
//!
//! A particle file is one of two kinds. An emitter file (`BASIC_EMITTER`)
//! decides when, how many and where particles are born, and names the file
//! that describes each particle in `EmitSpec`. A particle file
//! (`BILLBOARD_POINT`, `GRANNY`, `FXSPEC` or `DUMMY_EMITTER`) describes one
//! particle: how long it lives, how it moves and how it looks. An emitter file
//! may also name another emitter file in `EmitSpec`, which makes each of its
//! particles an emitter of its own.
//!
//! Distances stay in the file's own units, which are tenths of a metre in
//! the world. See `docs/FX-PARTICLE-SPEC.md` for what each property does.

use std::collections::BTreeMap;

use crate::fxparam::{ColorParam, ScalarParam, VectorParam};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticleType {
    BasicEmitter,
    DummyEmitter,
    BillboardPoint,
    RainEmitter,
    PlantEmitter,
    Granny,
    EmitterMap,
    FxSpec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Point,
    Box,
    /// `Cylinder` is listed by the client's editor but has no emitter class
    /// of its own. It is read as a capsule.
    Capsule,
    Ellipsoid,
    Spray,
}

/// How a billboard faces. The numbers are the client's stored values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    /// Faces the camera (`OrientationAxis = XYZ`).
    Xyz = 1,
    X = 2,
    Y = 3,
    Z = 4,
    /// Uses the emitter's own rotation (`OrientationAxis = NONE`).
    None = 5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Collision {
    Ignore = 1,
    Die = 2,
    Stop = 3,
    Bounce = 4,
    BounceDie = 5,
}

/// Every property of one particle file, with the client's defaults applied.
///
/// A property the file stores as an empty string has no parameter (`None`).
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleSpec {
    pub name: String,
    pub particle_type: ParticleType,

    // Emission. These are read from the emitter file.
    pub emit_spec: Option<String>,
    pub emit_fx_spec: Option<String>,
    pub emit_at_death_spec: Option<String>,
    pub do_child_emitter: bool,
    /// Seconds between simulation steps.
    pub update_rate: f32,
    pub emit_frequency: Option<ScalarParam>,
    pub number_to_emit: u32,
    /// 0 means no limit.
    pub max_active_emissions: u32,
    pub sub_frame: bool,
    pub min_particles_per_meter: f32,
    pub run_up: bool,
    pub run_up_cycles: u32,
    pub link_children: bool,
    pub link_to_camera: bool,
    pub lock_rotation: bool,
    pub children_inherit_momentum: bool,
    pub number_to_plant: u32,
    pub suppression: f32,
    pub min_emit_alpha: f32,
    pub max_emit_alpha: f32,
    pub shape: Shape,
    pub emitter_radius: Option<VectorParam>,
    pub within_radius: Option<ScalarParam>,
    pub capsule_radius: Option<ScalarParam>,
    pub height: Option<ScalarParam>,
    pub pos_z_radius: Option<ScalarParam>,
    pub neg_z_radius: Option<ScalarParam>,
    pub dome_amount: Option<ScalarParam>,
    pub box_size: Option<VectorParam>,
    pub ellipsoid_radii: Option<VectorParam>,
    pub spray_angle: Option<ScalarParam>,
    pub shell_thickness: Option<ScalarParam>,
    pub initial_particle_velocity: Option<ScalarParam>,
    pub align_to_normal: bool,
    pub attractor_position: Option<VectorParam>,
    pub attractor_strength: Option<ScalarParam>,
    pub collide_with_attractor: bool,
    pub use_chase_target: bool,
    pub initial_rotation_3d: Option<VectorParam>,
    pub delta_rotation_3d: Option<VectorParam>,
    pub delta_rotation_use_local_space: bool,

    // One particle's life and motion. These are read from the particle file.
    pub life_span: Option<ScalarParam>,
    pub trajectory: Option<VectorParam>,
    pub motion: Option<VectorParam>,
    pub drag: Option<ScalarParam>,
    pub buoyancy: Option<ScalarParam>,
    pub collision: Collision,

    // One particle's look.
    pub texture: Option<String>,
    pub texture_number: u32,
    pub specify_texture_per_weapon_color: bool,
    pub weapon_textures: Vec<(String, String)>,
    pub weapon_texture_numbers: Vec<(String, u32)>,
    pub texture2: Option<String>,
    pub texture2_atlassed: bool,
    pub texture2_anim_blend: bool,
    pub alpha_test_reference: Option<ScalarParam>,
    pub alpha_threshold_range: Option<ScalarParam>,
    pub alpha_ref_uses_emitter_lifespan: bool,
    pub granny_file: Option<String>,
    pub scale_3d: Option<VectorParam>,
    pub uniform_scale_3d: Option<ScalarParam>,
    pub source_blend: u32,
    pub dest_blend: u32,
    pub bloom_mode: u8,
    pub diffuse_color: Option<ColorParam>,
    pub ambient_color: Option<ColorParam>,
    pub animated_tint: Option<ColorParam>,
    pub color_influence: f32,
    pub use_particle_hueing: bool,
    pub particle_hue_colors: Option<ColorParam>,
    /// Fixed 4-stop hue palette (`ParticleHue0..3`), defaulting to `(0, 0.25, 0.5, 0.75)` splats.
    pub particle_hues: [[f32; 4]; 4],
    pub size_2d: Option<ScalarParam>,
    pub resize_each_update: bool,
    pub x_scale_2d: Option<ScalarParam>,
    pub y_scale_2d: Option<ScalarParam>,
    pub scale_each_update: bool,
    pub initial_rotation_2d: Option<ScalarParam>,
    pub delta_rotation_2d: Option<ScalarParam>,
    pub orientation: Orientation,
    pub lie_flat: bool,
    pub align_to_trajectory: bool,
    pub u_pivot: Option<ScalarParam>,
    pub v_pivot: Option<ScalarParam>,
    pub row_size: u32,
    pub column_size: u32,
    /// A negative start frame picks a random frame.
    pub start_frame: i32,
    pub frame_move_direction: i32,
    /// Seconds per flipbook frame. 0 holds the start frame.
    pub animation_speed: f32,
    pub max_distance_from_camera: f32,
    pub min_distance_from_camera: f32,
    pub alpha_falloff: f32,
    pub far_alpha_falloff: f32,
    pub scale_clamp_distance: f32,
    pub distance_scale_adjustment: f32,
    pub distance_rate_adjustment: f32,
    pub depth_bias: f32,
    pub back_face: bool,
    pub fast: bool,
    pub fast_grass: bool,
    pub sort: bool,
    pub blur_factor: f32,
    pub wind_multiplier: f32,
    pub wind_color_variation: f32,
    pub directional_shadow_casting_style: u32,
    pub omni_shadow_casting_style: u32,
    pub use_soft_particles: bool,
    pub soft_max_depth: Option<ScalarParam>,
    pub soft_sharpness: Option<ScalarParam>,
    pub use_lighting: bool,
    pub light_multiplier: f32,
    pub normal_curvature: f32,
    pub ignore_fog: bool,
    pub respect_fog: bool,
    pub area_guid: String,
    pub folder: String,
    /// Each particle draws a trail behind it.
    pub do_trail: bool,
    /// Each particle draws a second trail with its own two points. When set,
    /// both trails turn to follow the particle's motion.
    pub do_secondary_trail: bool,
    /// The trail's texture.
    pub trail_texture: Option<String>,
    pub specify_trail_texture_per_weapon_color: bool,
    pub weapon_trail_textures: Vec<(String, String)>,
    /// `TrailColor1` to `TrailColor4`. Colours 3 and 4 are the new end of
    /// the trail's two edges, and colours 1 and 2 the old end.
    pub trail_colors: [Option<ColorParam>; 4],
    /// Stretches the trail's colour fade. Missing means 1.
    pub trail_length_modifier: Option<ScalarParam>,
    /// How long, in seconds, each point of the trail lasts.
    pub trail_decay: Option<ScalarParam>,
    /// The seconds between new trail points. 0 adds one every frame.
    pub trail_add_rate: f32,
    /// The trail's two edge points, in the particle's frame.
    pub trail_vertex: [Option<VectorParam>; 2],
    /// The second trail's two edge points.
    pub secondary_trail_vertex: [Option<VectorParam>; 2],
}

/// The step in seconds for each `UpdateRate` name. Any other name gets the
/// `NORMAL` step.
pub fn update_rate_seconds(name: &str) -> f32 {
    match name.trim().to_ascii_uppercase().as_str() {
        "LOW" => 0.1,
        "LOWNORMAL" => 1.0 / 17.5,
        "HIGH" => 1.0 / 60.0,
        _ => 0.04,
    }
}

/// The Direct3D blend factor for a `D3DBLEND_*` name.
pub fn blend_factor(name: &str, default: u32) -> u32 {
    match name.trim().to_ascii_uppercase().as_str() {
        "D3DBLEND_ZERO" => 1,
        "D3DBLEND_ONE" => 2,
        "D3DBLEND_SRCCOLOR" => 3,
        "D3DBLEND_INVSRCCOLOR" => 4,
        "D3DBLEND_SRCALPHA" => 5,
        "D3DBLEND_INVSRCALPHA" => 6,
        "D3DBLEND_DESTALPHA" => 7,
        "D3DBLEND_INVDESTALPHA" => 8,
        "D3DBLEND_DESTCOLOR" => 9,
        "D3DBLEND_INVDESTCOLOR" => 10,
        "D3DBLEND_SRCALPHASAT" => 11,
        "D3DBLEND_BOTHSRCALPHA" => 12,
        "D3DBLEND_BOTHINVSRCALPHA" => 13,
        _ => default,
    }
}

fn flag(m: &BTreeMap<&str, &str>, key: &str, default: bool) -> bool {
    match m.get(key).map(|v| v.trim().to_ascii_lowercase()) {
        Some(v) if v == "true" => true,
        Some(v) if v == "false" => false,
        _ => default,
    }
}

fn num(m: &BTreeMap<&str, &str>, key: &str, default: f32) -> f32 {
    m.get(key)
        .and_then(|v| {
            let t = v.trim();
            t.parse::<f32>()
                .ok()
                .or_else(|| crate::fxspec::parse_range(t).map(|r| r.midpoint()))
        })
        .unwrap_or(default)
}

fn int(m: &BTreeMap<&str, &str>, key: &str, default: i32) -> i32 {
    m.get(key)
        .and_then(|v| {
            let t = v.trim();
            t.parse::<f32>()
                .ok()
                .or_else(|| crate::fxspec::parse_range(t).map(|r| r.midpoint()))
        })
        .map_or(default, |v| v as i32)
}

fn scalar(m: &BTreeMap<&str, &str>, key: &str) -> Option<ScalarParam> {
    m.get(key).and_then(|v| ScalarParam::parse(v))
}

fn vector(m: &BTreeMap<&str, &str>, key: &str) -> Option<VectorParam> {
    m.get(key).and_then(|v| VectorParam::parse(v))
}

fn color(m: &BTreeMap<&str, &str>, key: &str) -> Option<ColorParam> {
    m.get(key).and_then(|v| ColorParam::parse(v))
}

fn path(m: &BTreeMap<&str, &str>, key: &str) -> Option<String> {
    m.get(key)
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

impl ParticleSpec {
    /// Reads the properties of one particle file. Keys are given without
    /// their leading dot.
    pub fn read(m: &BTreeMap<&str, &str>) -> Self {
        let particle_type = match m.get("ParticleType").map(|v| v.trim()) {
            Some("DUMMY_EMITTER") => ParticleType::DummyEmitter,
            Some("BILLBOARD_POINT") => ParticleType::BillboardPoint,
            Some("RAIN_EMITTER") => ParticleType::RainEmitter,
            Some("PLANT_EMITTER") => ParticleType::PlantEmitter,
            Some("GRANNY") => ParticleType::Granny,
            Some("EMITTER_MAP") => ParticleType::EmitterMap,
            Some("FXSPEC") => ParticleType::FxSpec,
            _ => ParticleType::BasicEmitter,
        };
        let shape = match m.get("EmitterShape").map(|v| v.trim()) {
            Some("Box") => Shape::Box,
            Some("Cylinder" | "Capsule") => Shape::Capsule,
            Some("Ellipsoid") => Shape::Ellipsoid,
            Some("Spray") => Shape::Spray,
            _ => Shape::Point,
        };
        let orientation = match m.get("OrientationAxis").map(|v| v.trim()) {
            Some("X") => Orientation::X,
            Some("Y") => Orientation::Y,
            Some("Z") => Orientation::Z,
            Some("NONE") => Orientation::None,
            _ => Orientation::Xyz,
        };
        let collision = match m.get("CollisionResponse").map(|v| v.trim()) {
            Some("COLLIDE_DIE") => Collision::Die,
            Some("COLLIDE_STOP") => Collision::Stop,
            Some("COLLIDE_BOUNCE") => Collision::Bounce,
            Some("COLLIDE_BOUNCEDIE") => Collision::BounceDie,
            _ => Collision::Ignore,
        };
        let bloom_mode = m
            .get("BloomMode")
            .and_then(|v| crate::fxlightning::bloom_mode_from_name(v))
            .unwrap_or(2);
        let weapon_colors = [
            ("red", "Red"),
            ("orange", "Orange"),
            ("yellow", "Yellow"),
            ("green", "Green"),
            ("blue", "Blue"),
            ("purple", "Purple"),
            ("white", "White"),
        ];
        let mut weapon_textures = Vec::new();
        let mut weapon_texture_numbers = Vec::new();
        let mut weapon_trail_textures = Vec::new();
        for (lower, title) in weapon_colors {
            if let Some(p) = path(m, &format!("Texture_{title}")) {
                weapon_textures.push((lower.to_string(), p));
            }
            if let Some(v) = m
                .get(format!("TextureNum_{title}").as_str())
                .and_then(|s| s.trim().parse::<u32>().ok())
            {
                weapon_texture_numbers.push((lower.to_string(), v));
            }
            if let Some(p) = path(m, &format!("TrailTexture_{title}")) {
                weapon_trail_textures.push((lower.to_string(), p));
            }
        }
        let hue_stop = |key: &str, default: f32| -> [f32; 4] {
            m.get(key)
                .and_then(|v| crate::fxspec::parse_color(v))
                .unwrap_or([default; 4])
        };
        Self {
            name: m
                .get("Name")
                .map(|v| v.trim().to_string())
                .unwrap_or_default(),
            particle_type,
            emit_spec: path(m, "EmitSpec"),
            emit_fx_spec: path(m, "EmitFXSpec"),
            emit_at_death_spec: path(m, "EmitAtDeathSpec"),
            do_child_emitter: flag(m, "DoChildEmitter", false),
            update_rate: m.get("UpdateRate").map_or(0.04, |v| update_rate_seconds(v)),
            emit_frequency: scalar(m, "EmitFrequency"),
            number_to_emit: int(m, "NumberToEmit", 1).max(0) as u32,
            max_active_emissions: int(m, "MaxActiveEmissions", 1000).max(0) as u32,
            sub_frame: flag(m, "SubFrameParticleDistribution", false),
            min_particles_per_meter: num(m, "MinParticlesPerMeter", 0.0),
            run_up: flag(m, "RunUp", false),
            run_up_cycles: int(m, "RunUpCycles", 0).max(0) as u32,
            link_children: flag(m, "LinkChildren", false),
            link_to_camera: flag(m, "LinkToCamera", false),
            lock_rotation: flag(m, "LockRotation", false),
            children_inherit_momentum: flag(m, "ChildrenInheritMomentum", false),
            number_to_plant: int(m, "NumberToPlant", 0).max(0) as u32,
            suppression: num(m, "Suppression", 0.0),
            min_emit_alpha: num(m, "MinEmitAlpha", 0.0),
            max_emit_alpha: num(m, "MaxEmitAlpha", 1.0),
            shape,
            emitter_radius: vector(m, "EmitterRadius"),
            within_radius: scalar(m, "WithinRadius"),
            capsule_radius: scalar(m, "CapsuleRadius"),
            height: scalar(m, "Height"),
            pos_z_radius: scalar(m, "PosZRadius"),
            neg_z_radius: scalar(m, "NegZRadius"),
            dome_amount: scalar(m, "DomeAmount"),
            box_size: vector(m, "BoxSize"),
            ellipsoid_radii: vector(m, "EllipsoidRadii"),
            spray_angle: scalar(m, "SprayAngle"),
            shell_thickness: scalar(m, "ShellThickness"),
            initial_particle_velocity: scalar(m, "InitialParticleVelocity"),
            align_to_normal: flag(m, "AlignToNormal", false),
            attractor_position: vector(m, "AttractorPosition"),
            attractor_strength: scalar(m, "AttractorStrength"),
            collide_with_attractor: flag(m, "CollideWithAttractor", false),
            use_chase_target: flag(m, "UseChaseTarget", false),
            initial_rotation_3d: vector(m, "InitialRotation3D"),
            delta_rotation_3d: vector(m, "DeltaRotation3D"),
            delta_rotation_use_local_space: flag(m, "DeltaRotationUseLocalSpace", false),
            life_span: scalar(m, "LifeSpan"),
            trajectory: vector(m, "Trajectory"),
            motion: vector(m, "Motion"),
            drag: scalar(m, "Drag"),
            buoyancy: scalar(m, "Buoyancy"),
            collision,
            texture: path(m, "TextureName"),
            texture_number: int(m, "TextureNumber", 0).max(0) as u32,
            specify_texture_per_weapon_color: flag(m, "SpecifyTexturePerWeaponColor", false),
            weapon_textures,
            weapon_texture_numbers,
            texture2: path(m, "TextureName2"),
            texture2_atlassed: flag(m, "Texture2Atlassed", false),
            texture2_anim_blend: flag(m, "Texture2AnimBlend", false),
            alpha_test_reference: scalar(m, "AlphaTestReference"),
            alpha_threshold_range: scalar(m, "AlphaThresholdRange"),
            alpha_ref_uses_emitter_lifespan: flag(m, "AlphaRefUsesEmitterLifeSpan", false),
            granny_file: path(m, "GrannyFileName"),
            scale_3d: vector(m, "Scale3D"),
            uniform_scale_3d: scalar(m, "UniformScale3D"),
            source_blend: m.get("SourceBlend").map_or(5, |v| blend_factor(v, 5)),
            dest_blend: m.get("DestBlend").map_or(2, |v| blend_factor(v, 2)),
            bloom_mode,
            diffuse_color: color(m, "DiffuseColor"),
            ambient_color: color(m, "AmbientColor"),
            animated_tint: color(m, "AnimatedTintColor"),
            color_influence: num(m, "ColorInfluence", 1.0),
            use_particle_hueing: flag(m, "UseParticleHueing", false),
            particle_hue_colors: color(m, "ParticleHueColors"),
            particle_hues: [
                hue_stop("ParticleHue0", 0.0),
                hue_stop("ParticleHue1", 0.25),
                hue_stop("ParticleHue2", 0.5),
                hue_stop("ParticleHue3", 0.75),
            ],
            size_2d: scalar(m, "Size2D"),
            resize_each_update: flag(m, "ResizeEachUpdate", true),
            x_scale_2d: scalar(m, "XScale2D"),
            y_scale_2d: scalar(m, "YScale2D"),
            scale_each_update: flag(m, "ScaleEachUpdate", true),
            initial_rotation_2d: scalar(m, "InitialRotation2D"),
            delta_rotation_2d: scalar(m, "DeltaRotation2D"),
            orientation,
            lie_flat: flag(m, "LieFlat", false),
            align_to_trajectory: flag(m, "AlignToTrajectory", false),
            u_pivot: scalar(m, "UPivotOffset"),
            v_pivot: scalar(m, "VPivotOffset"),
            row_size: int(m, "RowSize", 1).max(1) as u32,
            column_size: int(m, "ColumnSize", 1).max(1) as u32,
            start_frame: int(m, "StartFrame", 0),
            frame_move_direction: int(m, "FrameMoveDirection", 0),
            animation_speed: num(m, "AnimationSpeed", 0.0),
            max_distance_from_camera: num(m, "MaxDistanceFromCamera", 0.0),
            min_distance_from_camera: num(m, "MinDistanceFromCamera", 0.0),
            alpha_falloff: num(m, "AlphaFalloff", 0.0),
            far_alpha_falloff: num(m, "FarAlphaFalloff", 0.0),
            scale_clamp_distance: num(m, "ScaleClampDistance", 0.0),
            distance_scale_adjustment: num(m, "DistanceScaleAdjustment", 1.0),
            distance_rate_adjustment: num(m, "DistanceRateAdjustment", 1.0),
            depth_bias: num(m, "DepthBias", 1.0),
            back_face: flag(m, "BackFace", true),
            fast: flag(m, "Fast", false),
            fast_grass: flag(m, "FastGrass", false),
            sort: flag(m, "Sort", true),
            blur_factor: num(m, "BlurFactor", 0.0),
            wind_multiplier: num(m, "WindMultiplier", 1.0),
            wind_color_variation: num(m, "WindColorVariation", 80.0),
            directional_shadow_casting_style: int(m, "DirectionalShadowCastingStyle", 3).max(0)
                as u32,
            omni_shadow_casting_style: int(m, "OmniShadowCastingStyle", 3).max(0) as u32,
            use_soft_particles: flag(m, "UseSoftParticles", false),
            soft_max_depth: scalar(m, "SoftParticle_MaxDepth"),
            soft_sharpness: scalar(m, "SoftParticle_Sharpness"),
            use_lighting: flag(m, "UseLighting", false),
            light_multiplier: num(m, "LightMultiplier", 1.0),
            normal_curvature: num(m, "NormalCurvature", 0.0),
            ignore_fog: flag(m, "IgnoreFog", false),
            respect_fog: flag(m, "RespectFog", true),
            area_guid: m
                .get("AreaGUID")
                .map(|v| v.trim().to_string())
                .unwrap_or_default(),
            folder: m
                .get("Folder")
                .map(|v| v.trim().to_string())
                .unwrap_or_default(),
            do_trail: flag(m, "DoTrail", false),
            do_secondary_trail: flag(m, "DoSecondaryTrail", false),
            trail_texture: path(m, "TrailTexture"),
            specify_trail_texture_per_weapon_color: flag(
                m,
                "SpecifyTrailTexturePerWeaponColor",
                false,
            ),
            weapon_trail_textures,
            trail_colors: [
                color(m, "TrailColor1"),
                color(m, "TrailColor2"),
                color(m, "TrailColor3"),
                color(m, "TrailColor4"),
            ],
            trail_length_modifier: scalar(m, "TrailLengthModifier"),
            trail_decay: scalar(m, "TrailDecay"),
            trail_add_rate: num(m, "TrailAddRate", 0.0),
            trail_vertex: [vector(m, "TrailVertex1"), vector(m, "TrailVertex2")],
            secondary_trail_vertex: [
                vector(m, "SecondaryTrailVertex1"),
                vector(m, "SecondaryTrailVertex2"),
            ],
        }
    }

    /// Reads a particle file's properties from its parsed text, where every
    /// key starts with a dot.
    pub fn from_properties(props: &BTreeMap<String, String>) -> Self {
        let m: BTreeMap<&str, &str> = props
            .iter()
            .map(|(k, v)| (k.strip_prefix('.').unwrap_or(k), v.as_str()))
            .collect();
        Self::read(&m)
    }

    /// True when this file emits particles rather than being one.
    pub fn is_emitter(&self) -> bool {
        matches!(self.particle_type, ParticleType::BasicEmitter)
    }
}

impl Default for ParticleSpec {
    fn default() -> Self {
        Self::read(&BTreeMap::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_client() {
        let s = ParticleSpec::default();
        assert_eq!(s.update_rate, 0.04);
        assert_eq!(s.number_to_emit, 1);
        assert_eq!(s.max_active_emissions, 1000);
        assert_eq!((s.source_blend, s.dest_blend), (5, 2));
        assert_eq!(s.bloom_mode, 2);
        assert!(s.resize_each_update && s.scale_each_update && s.back_face);
        assert_eq!(s.orientation, Orientation::Xyz);
        assert_eq!(s.collision, Collision::Ignore);
        assert_eq!(s.shape, Shape::Point);
        assert!(s.buoyancy.is_none());
        assert!(s.shell_thickness.is_none());
        assert_eq!(s.trail_add_rate, 0.0);
        assert_eq!(s.run_up_cycles, 0);
        assert_eq!(s.light_multiplier, 1.0);
        assert_eq!(s.normal_curvature, 0.0);
        assert_eq!(s.wind_color_variation, 80.0);
        assert_eq!(s.directional_shadow_casting_style, 3);
        assert_eq!(s.omni_shadow_casting_style, 3);
        assert_eq!(s.particle_hues, [[0.0; 4], [0.25; 4], [0.5; 4], [0.75; 4]]);
    }

    #[test]
    fn reads_secondary_texture_lighting_and_weapon_color_properties() {
        let mut m = BTreeMap::new();
        m.insert("RunUp", "true");
        m.insert("RunUpCycles", "8");
        m.insert("TextureName2", "\\art\\fx\\tex\\mask");
        m.insert("Texture2Atlassed", "true");
        m.insert("Texture2AnimBlend", "true");
        m.insert("AlphaTestReference", "[0:0.1:L][1:0.9:L]O");
        m.insert("AlphaThresholdRange", "0.25");
        m.insert("AlphaRefUsesEmitterLifeSpan", "true");
        m.insert("UseLighting", "true");
        m.insert("LightMultiplier", "2.5");
        m.insert("NormalCurvature", "0.6");
        m.insert("DeltaRotationUseLocalSpace", "true");
        m.insert("SpecifyTexturePerWeaponColor", "true");
        m.insert("Texture_Red", "sabers/red_glow");
        m.insert("TextureNum_Red", "4");
        m.insert("SpecifyTrailTexturePerWeaponColor", "true");
        m.insert("TrailTexture_Blue", "sabers/blue_trail");
        m.insert("ParticleHue0", "#1,0,0,0");
        let s = ParticleSpec::read(&m);
        assert!(s.run_up);
        assert_eq!(s.run_up_cycles, 8);
        assert_eq!(s.texture2.as_deref(), Some("\\art\\fx\\tex\\mask"));
        assert!(s.texture2_atlassed && s.texture2_anim_blend);
        assert!(s.alpha_test_reference.is_some());
        assert!(s.alpha_threshold_range.is_some());
        assert!(s.alpha_ref_uses_emitter_lifespan);
        assert!(s.use_lighting);
        assert_eq!(s.light_multiplier, 2.5);
        assert_eq!(s.normal_curvature, 0.6);
        assert!(s.delta_rotation_use_local_space);
        assert!(s.specify_texture_per_weapon_color);
        assert_eq!(
            s.weapon_textures,
            vec![("red".into(), "sabers/red_glow".into())]
        );
        assert_eq!(s.weapon_texture_numbers, vec![("red".into(), 4)]);
        assert!(s.specify_trail_texture_per_weapon_color);
        assert_eq!(
            s.weapon_trail_textures,
            vec![("blue".into(), "sabers/blue_trail".into())]
        );
        assert_eq!(s.particle_hues[0], [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(s.particle_hues[1], [0.25; 4]);
    }

    #[test]
    fn reads_vectors_with_ranges_and_update_rate_names() {
        let mut m = BTreeMap::new();
        m.insert("Trajectory", "(<-0.01,0.01,0.5,0>,0.1,0)");
        m.insert("UpdateRate", "HIGH");
        m.insert("EmitterShape", "Cylinder");
        let s = ParticleSpec::read(&m);
        let mut seed = 7;
        let v = s.trajectory.as_ref().unwrap().get(0.0, &mut seed, 0.0);
        assert!(v[0].abs() <= 0.01 && v[1] == 0.1 && v[2] == 0.0);
        assert!((s.update_rate - 1.0 / 60.0).abs() < 1e-6);
        assert_eq!(s.shape, Shape::Capsule);
    }
}
