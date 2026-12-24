//! Clean-room OpenGL 3.3 Core / GLES 3.00 shaders and scene lighting presets
//! for the Outfit Designer 3D viewport.
//!
//! Mirrors OpenHero's linear-space lighting, analytical `swtor_preview_ramp`
//! with optional `ui_character_portrait_lightramp.dds` LUT override, `SkinB`
//! subsurface/flush/rim shading, `Garment` metallic/sheen/palette shading,
//! `HairC` anisotropic dual-lobe specular, `Eye` dual-normal iris/cornea
//! shading, `Uber` fallback, `SaberBlade` core+glow rendering, and
//! `PlatformDisc` ground stand.
//!
//! Skeletal skinning uses a `std140` `GL_UNIFORM_BUFFER` (`BonePalette`) of up
//! to 256 `mat4` joints (`16384` bytes, guaranteed by both GL 3.3 and GLES 3.0)
//! paired with compacted per-submesh palettes (`SkinnedMeshData::used_bones`).

use crate::url::ScenePreset;

/// Maximum number of bones supported per draw call in the `BonePalette` UBO.
///
/// 256 `mat4` values occupy 16,384 bytes, matching the guaranteed minimum
/// `GL_MAX_UNIFORM_BLOCK_SIZE` in OpenGL 3.3 Core and OpenGL ES 3.0.
pub const MAX_BONE_PALETTE: usize = 256;

/// Uniform buffer binding point for the `BonePalette` block.
pub const BONE_UBO_BINDING: u32 = 0;

/// Shader program families compiled for the Outfit Designer renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShaderProgramKind {
    SkinB,
    Garment,
    HairC,
    Eye,
    Uber,
    SaberBlade,
    PlatformDisc,
    Backdrop,
    Blit,
}

impl ShaderProgramKind {
    /// All nine shader program kinds compiled by the renderer.
    pub const ALL: [ShaderProgramKind; 9] = [
        Self::SkinB,
        Self::Garment,
        Self::HairC,
        Self::Eye,
        Self::Uber,
        Self::SaberBlade,
        Self::PlatformDisc,
        Self::Backdrop,
        Self::Blit,
    ];

    /// Maps a [`crate::scene::DesignerShaderKind`] to its GL shader program.
    pub const fn from_designer_shader(kind: crate::scene::DesignerShaderKind) -> Self {
        match kind {
            crate::scene::DesignerShaderKind::SkinB => Self::SkinB,
            crate::scene::DesignerShaderKind::Garment => Self::Garment,
            crate::scene::DesignerShaderKind::HairC => Self::HairC,
            crate::scene::DesignerShaderKind::Eye => Self::Eye,
            crate::scene::DesignerShaderKind::Uber => Self::Uber,
            crate::scene::DesignerShaderKind::SaberBlade => Self::SaberBlade,
        }
    }

    /// Returns the vertex and fragment GLSL bodies (without `#version` header).
    pub const fn sources(self) -> (&'static str, &'static str) {
        match self {
            Self::SkinB => (SKINNED_MESH_VERTEX, SKIN_B_FRAGMENT),
            Self::Garment => (SKINNED_MESH_VERTEX, GARMENT_FRAGMENT),
            Self::HairC => (SKINNED_MESH_VERTEX, HAIR_C_FRAGMENT),
            Self::Eye => (SKINNED_MESH_VERTEX, EYE_FRAGMENT),
            Self::Uber => (SKINNED_MESH_VERTEX, UBER_FRAGMENT),
            Self::SaberBlade => (SABER_BLADE_VERTEX, SABER_BLADE_FRAGMENT),
            Self::PlatformDisc => (PLATFORM_DISC_VERTEX, PLATFORM_DISC_FRAGMENT),
            Self::Backdrop => (FULLSCREEN_QUAD_VERTEX, BACKDROP_FRAGMENT),
            Self::Blit => (FULLSCREEN_QUAD_VERTEX, BLIT_FRAGMENT),
        }
    }
}

/// Linear-space lighting and backdrop colors for a [`ScenePreset`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SceneLighting {
    pub preset: ScenePreset,
    /// Unit vector pointing toward the primary key light.
    pub key_dir: [f32; 3],
    /// Linear RGB intensity of the key light.
    pub key_color: [f32; 3],
    /// Unit vector pointing toward the secondary fill light.
    pub fill_dir: [f32; 3],
    /// Linear RGB intensity of the fill light.
    pub fill_color: [f32; 3],
    /// Unit vector pointing toward the back/rim light.
    pub rim_dir: [f32; 3],
    /// Linear RGB intensity of the rim light.
    pub rim_color: [f32; 3],
    /// Hemisphere upper ambient color in linear RGB.
    pub sky_color: [f32; 3],
    /// Hemisphere lower bounce color in linear RGB.
    pub ground_color: [f32; 3],
    /// Top color of the viewport backdrop gradient in sRGB.
    pub backdrop_top: [f32; 3],
    /// Bottom color of the viewport backdrop gradient in sRGB.
    pub backdrop_bottom: [f32; 3],
    /// Accent color for the ground platform disc ring in sRGB.
    pub platform_color: [f32; 3],
    /// Exposure multiplier applied before sRGB encoding.
    pub exposure: f32,
}

impl SceneLighting {
    /// Returns true if every vector and color component is finite.
    pub fn is_finite(&self) -> bool {
        self.key_dir.iter().all(|v| v.is_finite())
            && self.key_color.iter().all(|v| v.is_finite())
            && self.fill_dir.iter().all(|v| v.is_finite())
            && self.fill_color.iter().all(|v| v.is_finite())
            && self.rim_dir.iter().all(|v| v.is_finite())
            && self.rim_color.iter().all(|v| v.is_finite())
            && self.sky_color.iter().all(|v| v.is_finite())
            && self.ground_color.iter().all(|v| v.is_finite())
            && self.backdrop_top.iter().all(|v| v.is_finite())
            && self.backdrop_bottom.iter().all(|v| v.is_finite())
            && self.platform_color.iter().all(|v| v.is_finite())
            && self.exposure.is_finite()
    }
}

/// Returns the lighting rig and backdrop colors for a [`ScenePreset`].
pub fn lighting_for_preset(preset: ScenePreset) -> SceneLighting {
    match preset {
        ScenePreset::Hangar => SceneLighting {
            preset,
            key_dir: normalize3([0.45, 0.78, 0.55]),
            key_color: [1.10, 1.08, 1.04],
            fill_dir: normalize3([-0.62, 0.28, 0.35]),
            fill_color: [0.30, 0.36, 0.46],
            rim_dir: normalize3([-0.25, 0.52, -0.82]),
            rim_color: [0.55, 0.65, 0.80],
            sky_color: [0.24, 0.28, 0.35],
            ground_color: [0.10, 0.11, 0.14],
            backdrop_top: [0.13, 0.16, 0.21],
            backdrop_bottom: [0.06, 0.08, 0.10],
            platform_color: [0.36, 0.48, 0.62],
            exposure: 1.0,
        },
        ScenePreset::Tatooine => SceneLighting {
            preset,
            key_dir: normalize3([0.58, 0.74, 0.42]),
            key_color: [1.26, 1.06, 0.80],
            fill_dir: normalize3([-0.55, 0.35, 0.45]),
            fill_color: [0.34, 0.38, 0.46],
            rim_dir: normalize3([-0.38, 0.45, -0.80]),
            rim_color: [0.75, 0.60, 0.42],
            sky_color: [0.32, 0.42, 0.58],
            ground_color: [0.26, 0.19, 0.12],
            backdrop_top: [0.27, 0.38, 0.52],
            backdrop_bottom: [0.46, 0.36, 0.25],
            platform_color: [0.72, 0.56, 0.36],
            exposure: 1.02,
        },
        ScenePreset::Sunlight => SceneLighting {
            preset,
            key_dir: normalize3([0.40, 0.86, 0.52]),
            key_color: [1.20, 1.16, 1.08],
            fill_dir: normalize3([-0.60, 0.38, 0.40]),
            fill_color: [0.36, 0.44, 0.58],
            rim_dir: normalize3([-0.20, 0.50, -0.84]),
            rim_color: [0.62, 0.68, 0.78],
            sky_color: [0.34, 0.44, 0.60],
            ground_color: [0.18, 0.17, 0.15],
            backdrop_top: [0.24, 0.38, 0.56],
            backdrop_bottom: [0.14, 0.19, 0.26],
            platform_color: [0.54, 0.64, 0.76],
            exposure: 1.04,
        },
        ScenePreset::Night => SceneLighting {
            preset,
            key_dir: normalize3([0.36, 0.70, 0.60]),
            key_color: [0.72, 0.82, 1.12],
            fill_dir: normalize3([-0.65, 0.22, 0.32]),
            fill_color: [0.20, 0.24, 0.38],
            rim_dir: normalize3([-0.18, 0.58, -0.80]),
            rim_color: [0.58, 0.72, 1.00],
            sky_color: [0.14, 0.18, 0.28],
            ground_color: [0.06, 0.07, 0.11],
            backdrop_top: [0.05, 0.07, 0.13],
            backdrop_bottom: [0.02, 0.03, 0.06],
            platform_color: [0.32, 0.46, 0.76],
            exposure: 1.08,
        },
        ScenePreset::Studio => SceneLighting {
            preset,
            key_dir: normalize3([0.44, 0.70, 0.62]),
            key_color: [1.10, 1.08, 1.05],
            fill_dir: normalize3([-0.62, 0.30, 0.42]),
            fill_color: [0.42, 0.44, 0.48],
            rim_dir: normalize3([0.05, 0.52, -0.85]),
            rim_color: [0.70, 0.72, 0.76],
            sky_color: [0.26, 0.27, 0.30],
            ground_color: [0.14, 0.14, 0.16],
            backdrop_top: [0.15, 0.16, 0.19],
            backdrop_bottom: [0.09, 0.10, 0.12],
            platform_color: [0.52, 0.54, 0.58],
            exposure: 1.0,
        },
    }
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len <= f32::EPSILON {
        [0.0, 1.0, 0.0]
    } else {
        [v[0] / len, v[1] / len, v[2] / len]
    }
}

/// Returns the GLSL version/precision header for desktop OpenGL 3.3 Core or GLES 3.00.
pub const fn glsl_header(is_embedded: bool) -> &'static str {
    if is_embedded {
        "#version 300 es\nprecision highp float;\nprecision highp int;\n"
    } else {
        "#version 330 core\n"
    }
}

/// Assembles a complete GLSL shader stage by prepending the version header.
pub fn assemble_shader(is_embedded: bool, body: &str) -> String {
    format!("{}{}", glsl_header(is_embedded), body)
}

macro_rules! common_glsl_helpers {
    () => {
        r#"
const float PI = 3.14159265;

vec3 srgb_to_linear(vec3 c) {
    vec3 clamped = max(c, vec3(0.0));
    vec3 lo = clamped / 12.92;
    vec3 hi = pow((clamped + 0.055) / 1.055, vec3(2.4));
    return mix(hi, lo, vec3(lessThanEqual(clamped, vec3(0.04045))));
}

vec3 linear_to_srgb(vec3 c) {
    vec3 clamped = clamp(c, vec3(0.0), vec3(1.0));
    vec3 lo = clamped * 12.92;
    vec3 hi = 1.055 * pow(max(clamped, vec3(1e-5)), vec3(1.0 / 2.4)) - 0.055;
    return mix(hi, lo, vec3(lessThanEqual(clamped, vec3(0.0031308))));
}

vec3 swtor_preview_ramp(float ndotl, float shadow) {
    float lit = clamp(ndotl * 0.5 + 0.5, 0.0, 1.0);
    float value = mix(0.12, 1.0, lit * lit * (3.0 - 2.0 * lit));
    return vec3(1.0, 0.975, 0.95) * value * mix(0.72, 1.0, clamp(shadow, 0.0, 1.0));
}

vec3 eval_light_ramp(
    sampler2D ramp_tex,
    int has_ramp,
    int use_ramp,
    float ndotl,
    float shadow
) {
    if (has_ramp == 1 && use_ramp == 1) {
        float u = clamp(ndotl * 0.484375 + 0.5, 0.015625, 0.984375);
        float v = (clamp(shadow, 0.0, 1.0) * 2.0 + 0.5) / 4.0;
        vec3 sampled = texture(ramp_tex, vec2(u, v)).rgb;
        return mix(vec3(0.12), vec3(1.0), sampled) * mix(0.72, 1.0, clamp(shadow, 0.0, 1.0));
    }
    return swtor_preview_ramp(ndotl, shadow);
}

mat3 build_tbn(vec3 geom_n, vec4 tang, vec3 world_pos, vec2 uv) {
    float tlen = dot(tang.xyz, tang.xyz);
    if (tlen > 1e-5) {
        vec3 T = normalize(tang.xyz - geom_n * dot(geom_n, tang.xyz));
        vec3 B = cross(geom_n, T) * (tang.w < 0.0 ? -1.0 : 1.0);
        return mat3(T, B, geom_n);
    }
    vec3 dp1 = dFdx(world_pos);
    vec3 dp2 = dFdy(world_pos);
    vec2 duv1 = dFdx(uv);
    vec2 duv2 = dFdy(uv);
    vec3 dp2perp = cross(dp2, geom_n);
    vec3 dp1perp = cross(geom_n, dp1);
    vec3 T = dp2perp * duv1.x + dp1perp * duv2.x;
    vec3 B = dp2perp * duv1.y + dp1perp * duv2.y;
    float invmax = inversesqrt(max(dot(T, T), dot(B, B)) + 1e-8);
    return mat3(T * invmax, B * invmax, geom_n);
}

vec3 hemisphere_ambient(vec3 n, vec3 sky, vec3 ground) {
    float h = clamp(n.y * 0.5 + 0.5, 0.0, 1.0);
    return mix(ground, sky, h);
}

vec3 hemisphere_sky_reflection(vec3 n, vec3 v, vec3 gloss_rgb, float gloss_a, vec3 sky_col, float scale) {
    vec3 vr = reflect(-v, n);
    float sky_y = clamp(normalize(vr).y * 0.5 + 0.5, 0.0, 1.0);
    float sky_power = gloss_a * 16.0 + 3.0;
    vec3 gloss_sat = clamp(gloss_rgb, vec3(0.0), vec3(1.0));
    float gloss_att = 1.0 - dot(gloss_sat, vec3(0.4, 0.5, 0.1)) * 0.6;
    return sky_col * gloss_att * gloss_sat * pow(max(sky_y, 1e-5), sky_power) * scale;
}
"#
    };
}

macro_rules! common_lighting_uniforms {
    () => {
        r#"
in vec3 v_world_pos;
in vec3 v_normal;
in vec4 v_tangent;
in vec2 v_uv0;
in vec2 v_uv1;

uniform vec3 u_eye;
uniform vec3 u_key_dir;
uniform vec3 u_key_color;
uniform vec3 u_fill_dir;
uniform vec3 u_fill_color;
uniform vec3 u_rim_dir;
uniform vec3 u_rim_color;
uniform vec3 u_sky_color;
uniform vec3 u_ground_color;
uniform float u_exposure;

uniform sampler2D u_diffuse;
uniform sampler2D u_normal;
uniform sampler2D u_specular;
uniform sampler2D u_roughness;
uniform sampler2D u_emissive;
uniform sampler2D u_lightramp;

uniform int u_has_diffuse;
uniform int u_has_normal;
uniform int u_has_specular;
uniform int u_has_roughness;
uniform int u_has_emissive;
uniform int u_has_lightramp;
uniform int u_use_lightramp;

uniform float u_cut;
uniform int u_unlit;
uniform vec4 u_tint_color;
uniform float u_rim_width;
uniform float u_rim_strength;

out vec4 out_colour;
"#
    };
}

/// Shared skeletal + rigid-attachment vertex shader using `BonePalette` UBO.
pub const SKINNED_MESH_VERTEX: &str = r#"
layout(location = 0) in vec3 a_position;
layout(location = 1) in vec3 a_normal;
layout(location = 2) in vec4 a_tangent;
layout(location = 3) in vec2 a_uv0;
layout(location = 4) in vec2 a_uv1;
layout(location = 5) in vec4 a_bone_indices;
layout(location = 6) in vec4 a_bone_weights;

layout(std140) uniform BonePalette {
    mat4 u_bones[256];
};

uniform mat4 u_model;
uniform mat4 u_view_proj;
uniform int u_has_skin;

out vec3 v_world_pos;
out vec3 v_normal;
out vec4 v_tangent;
out vec2 v_uv0;
out vec2 v_uv1;

void main() {
    vec4 pos = vec4(a_position, 1.0);
    vec3 norm = a_normal;
    vec3 tang = a_tangent.xyz;

    if (u_has_skin == 1) {
        ivec4 bi = clamp(ivec4(a_bone_indices + vec4(0.5)), ivec4(0), ivec4(255));
        vec4 bw = a_bone_weights;
        float total = bw.x + bw.y + bw.z + bw.w;
        if (total > 1e-5) {
            bw /= total;
            mat4 skin = u_bones[bi.x] * bw.x
                      + u_bones[bi.y] * bw.y
                      + u_bones[bi.z] * bw.z
                      + u_bones[bi.w] * bw.w;
            pos = skin * pos;
            mat3 skin3 = mat3(skin);
            norm = skin3 * norm;
            tang = skin3 * tang;
        }
    }

    vec4 world_pos = u_model * pos;
    mat3 model3 = mat3(u_model);
    v_world_pos = world_pos.xyz;
    float nlen = length(norm);
    v_normal = nlen > 1e-6 ? normalize(model3 * norm) : vec3(0.0, 1.0, 0.0);
    float tlen = length(tang);
    v_tangent = vec4(tlen > 1e-6 ? normalize(model3 * tang) : vec3(1.0, 0.0, 0.0), a_tangent.w);
    v_uv0 = a_uv0;
    v_uv1 = a_uv1;
    gl_Position = u_view_proj * world_pos;
}
"#;

/// `SkinB` character skin fragment shader (subsurface RGB-split ramp,
/// `FaceLayers`, `AgeMap`, `FlushTone`, `FleshBrightness`, rim & sky reflection).
pub const SKIN_B_FRAGMENT: &str = concat!(
    r#"
"#,
    // Common uniforms + SkinB extras
    r#"
in vec3 v_world_pos;
in vec3 v_normal;
in vec4 v_tangent;
in vec2 v_uv0;
in vec2 v_uv1;

uniform vec3 u_eye;
uniform vec3 u_key_dir;
uniform vec3 u_key_color;
uniform vec3 u_fill_dir;
uniform vec3 u_fill_color;
uniform vec3 u_rim_dir;
uniform vec3 u_rim_color;
uniform vec3 u_sky_color;
uniform vec3 u_ground_color;
uniform float u_exposure;

uniform sampler2D u_diffuse;
uniform sampler2D u_normal;
uniform sampler2D u_specular;
uniform sampler2D u_roughness;
uniform sampler2D u_emissive;
uniform sampler2D u_lightramp;
uniform sampler2D u_age_map;
uniform sampler2D u_complexion;
uniform sampler2D u_cosmetics;
uniform sampler2D u_facepaint;

uniform int u_has_diffuse;
uniform int u_has_normal;
uniform int u_has_specular;
uniform int u_has_roughness;
uniform int u_has_emissive;
uniform int u_has_lightramp;
uniform int u_use_lightramp;
uniform int u_has_age_map;
uniform int u_has_complexion;
uniform int u_has_cosmetics;
uniform int u_has_facepaint;
uniform int u_face_layers_baked;

uniform float u_cut;
uniform int u_unlit;
uniform vec4 u_tint_color;
uniform float u_rim_width;
uniform float u_rim_strength;
uniform vec3 u_flush_tone;
uniform float u_flesh_brightness;

out vec4 out_colour;
"#,
    r#"
const float PI = 3.14159265;

vec3 srgb_to_linear(vec3 c) {
    vec3 clamped = max(c, vec3(0.0));
    vec3 lo = clamped / 12.92;
    vec3 hi = pow((clamped + 0.055) / 1.055, vec3(2.4));
    return mix(hi, lo, vec3(lessThanEqual(clamped, vec3(0.04045))));
}

vec3 linear_to_srgb(vec3 c) {
    vec3 clamped = clamp(c, vec3(0.0), vec3(1.0));
    vec3 lo = clamped * 12.92;
    vec3 hi = 1.055 * pow(max(clamped, vec3(1e-5)), vec3(1.0 / 2.4)) - 0.055;
    return mix(hi, lo, vec3(lessThanEqual(clamped, vec3(0.0031308))));
}

vec3 swtor_preview_ramp(float ndotl, float shadow) {
    float lit = clamp(ndotl * 0.5 + 0.5, 0.0, 1.0);
    float value = mix(0.12, 1.0, lit * lit * (3.0 - 2.0 * lit));
    return vec3(1.0, 0.975, 0.95) * value * mix(0.72, 1.0, clamp(shadow, 0.0, 1.0));
}

vec3 eval_light_ramp(
    sampler2D ramp_tex,
    int has_ramp,
    int use_ramp,
    float ndotl,
    float shadow
) {
    if (has_ramp == 1 && use_ramp == 1) {
        float u = clamp(ndotl * 0.484375 + 0.5, 0.015625, 0.984375);
        float v = (clamp(shadow, 0.0, 1.0) * 2.0 + 0.5) / 4.0;
        vec3 sampled = texture(ramp_tex, vec2(u, v)).rgb;
        return mix(vec3(0.12), vec3(1.0), sampled) * mix(0.72, 1.0, clamp(shadow, 0.0, 1.0));
    }
    return swtor_preview_ramp(ndotl, shadow);
}

mat3 build_tbn(vec3 geom_n, vec4 tang, vec3 world_pos, vec2 uv) {
    float tlen = dot(tang.xyz, tang.xyz);
    if (tlen > 1e-5) {
        vec3 T = normalize(tang.xyz - geom_n * dot(geom_n, tang.xyz));
        vec3 B = cross(geom_n, T) * (tang.w < 0.0 ? -1.0 : 1.0);
        return mat3(T, B, geom_n);
    }
    vec3 dp1 = dFdx(world_pos);
    vec3 dp2 = dFdy(world_pos);
    vec2 duv1 = dFdx(uv);
    vec2 duv2 = dFdy(uv);
    vec3 dp2perp = cross(dp2, geom_n);
    vec3 dp1perp = cross(geom_n, dp1);
    vec3 T = dp2perp * duv1.x + dp1perp * duv2.x;
    vec3 B = dp2perp * duv1.y + dp1perp * duv2.y;
    float invmax = inversesqrt(max(dot(T, T), dot(B, B)) + 1e-8);
    return mat3(T * invmax, B * invmax, geom_n);
}

vec3 hemisphere_ambient(vec3 n, vec3 sky, vec3 ground) {
    float h = clamp(n.y * 0.5 + 0.5, 0.0, 1.0);
    return mix(ground, sky, h);
}

vec3 hemisphere_sky_reflection(vec3 n, vec3 v, vec3 gloss_rgb, float gloss_a, vec3 sky_col, float scale) {
    vec3 vr = reflect(-v, n);
    float sky_y = clamp(normalize(vr).y * 0.5 + 0.5, 0.0, 1.0);
    float sky_power = gloss_a * 16.0 + 3.0;
    vec3 gloss_sat = clamp(gloss_rgb, vec3(0.0), vec3(1.0));
    float gloss_att = 1.0 - dot(gloss_sat, vec3(0.4, 0.5, 0.1)) * 0.6;
    return sky_col * gloss_att * gloss_sat * pow(max(sky_y, 1e-5), sky_power) * scale;
}

void main() {
    vec4 texel = u_has_diffuse == 1
        ? texture(u_diffuse, v_uv0)
        : vec4(0.62, 0.50, 0.44, 1.0);
    texel.rgb *= u_tint_color.rgb;
    float alpha = texel.a * u_tint_color.a;
    if (u_cut > 0.0 && alpha < u_cut) {
        discard;
    }

    vec3 base_lin = max(texel.rgb, vec3(0.0));
    float age_b = 1.0;
    vec2 age_delta = vec2(0.0);
    if (u_has_age_map == 1) {
        vec4 age_sample = texture(u_age_map, v_uv0);
        vec2 age_xy = age_sample.wy * 2.0 - vec2(1.0);
        age_delta = vec2(age_xy.x, -age_xy.y);
        age_b = age_sample.z;
    }

    vec3 flush_lin = srgb_to_linear(clamp(u_flush_tone, vec3(0.0), vec3(1.0)));
    vec3 flush_mod = mix(flush_lin, vec3(1.0), age_b);

    if (u_face_layers_baked == 0) {
        if (u_has_complexion == 1) {
            base_lin *= texture(u_complexion, v_uv0).rgb;
        }
        base_lin *= flush_mod;
        if (u_has_cosmetics == 1) {
            vec4 cos_tex = texture(u_cosmetics, v_uv0);
            base_lin = mix(base_lin, cos_tex.rgb, cos_tex.a);
        }
        if (u_has_facepaint == 1) {
            vec4 fp_tex = texture(u_facepaint, v_uv0);
            base_lin = mix(base_lin, fp_tex.rgb, fp_tex.a);
        }
    }

    if (u_unlit == 1) {
        out_colour = vec4(linear_to_srgb(base_lin * u_exposure), alpha);
        return;
    }

    vec3 geom_N = normalize(v_normal);
    if (!gl_FrontFacing) {
        geom_N = -geom_N;
    }
    mat3 tbn = build_tbn(geom_N, v_tangent, v_world_pos, v_uv0);
    vec3 N = geom_N;
    if (u_has_normal == 1) {
        vec3 nsample = texture(u_normal, v_uv0).rgb * 2.0 - 1.0;
        N = normalize(tbn * nsample);
    }
    if (u_has_age_map == 1) {
        N = normalize(N + tbn[0] * age_delta.x + tbn[1] * age_delta.y);
    }

    vec3 eye_vec = u_eye - v_world_pos;
    vec3 V = dot(eye_vec, eye_vec) > 1e-8 ? normalize(eye_vec) : vec3(0.0, 0.0, 1.0);

    vec4 raw_gloss = u_has_specular == 1
        ? texture(u_specular, v_uv0)
        : vec4(0.18, 0.18, 0.18, 0.35);
    float age_gloss = age_b * 4.0 - 3.0;
    vec4 gloss = vec4(raw_gloss.rgb * (0.625 * age_gloss), raw_gloss.a);

    vec3 skin_diffuse = u_face_layers_baked == 1 ? base_lin * flush_mod : base_lin;

    vec3 L = normalize(u_key_dir);
    float ndotl_raw = dot(N, L);
    float geom_ndotl_raw = dot(geom_N, L);
    float ndotl = mix(ndotl_raw, ndotl_raw * 0.5 + 0.5, 0.25);
    float geom_ndotl = mix(geom_ndotl_raw, geom_ndotl_raw * 0.5 + 0.5, 0.25);
    float shadow_raw = clamp((ndotl + 0.25) * 6.0, 0.0, 1.0);
    float shadow_term = clamp(shadow_raw + 0.15, 0.0, 1.0);

    // 3-tap RGB-split subsurface ramp lookup across [-1, 1] NdotL.
    float ndotl_s = clamp(ndotl * 0.9477 + 0.0523, 0.0, 1.0);
    float geom_s = clamp(geom_ndotl * 0.865 + 0.135, 0.0, 1.0);
    float scatter_r = mix(ndotl_s, geom_s, 0.54);
    float scatter_gb = min(mix(ndotl_s, geom_s, 0.21), scatter_r + 0.03);
    float scatter_t = clamp(ndotl_raw + 0.85, 0.0, 1.0);
    float u_r = mix(ndotl, scatter_r, scatter_t);
    float u_gb = mix(ndotl, scatter_gb, scatter_t);

    float ramp_r = eval_light_ramp(u_lightramp, u_has_lightramp, u_use_lightramp, u_r, shadow_term).r;
    vec2 ramp_gb = eval_light_ramp(u_lightramp, u_has_lightramp, u_use_lightramp, u_gb, shadow_term).gb;
    float boost_r = shadow_term * 0.15 * clamp(u_r, 0.0, 1.0) + 0.925;
    float boost_gb = shadow_term * 0.15 * clamp(u_gb, 0.0, 1.0) + 0.925;
    vec3 ramp_rgb = vec3(ramp_r * boost_r, ramp_gb.x * boost_gb, ramp_gb.y * boost_gb) * 1.05;

    // Back-facing subsurface wrap scatter.
    float wrap_u = mix(ndotl, ndotl_raw * 0.5 - 0.5, 0.35);
    vec3 wrap_ramp = eval_light_ramp(u_lightramp, u_has_lightramp, u_use_lightramp, wrap_u, 0.0) * 0.97;
    ramp_rgb = mix(ramp_rgb, wrap_ramp, clamp(-0.25 * ndotl_raw, 0.0, 1.0));

    float shadow_lift = clamp(0.35 - ndotl, 0.0, 1.0) * 0.1125;
    vec3 base_light = ramp_rgb * u_key_color + vec3(shadow_lift);

    // Phong specular (gloss.a * 64 + 1).
    float spec_shadow = clamp(shadow_raw * 2.0 + 0.333, 0.0, 1.0);
    vec3 R = reflect(-L, N);
    float rdotv = clamp(dot(R, V), 1e-5, 1.0);
    float spec_term = pow(rdotv, gloss.a * 64.0 + 1.0);
    vec3 spec = (spec_shadow * gloss.rgb) * spec_term * clamp(ndotl * 6.0, 0.0, 1.0);

    // Flush velvet sheen on light-facing grazing lobes.
    float flesh_velvet = clamp((geom_s - 0.27) * 3.0, 0.0, 1.0) * u_flesh_brightness;
    vec3 surface_col = skin_diffuse + spec * flush_mod + base_lin * flush_lin * flesh_velvet;

    // Fill light + hemisphere sky/ground ambient.
    vec3 fill_l = normalize(u_fill_dir);
    float fill_ndotl = clamp(dot(N, fill_l) * 0.5 + 0.5, 0.0, 1.0);
    vec3 amb = hemisphere_ambient(N, u_sky_color, u_ground_color);
    vec3 lit = surface_col * base_light + skin_diffuse * (amb + u_fill_color * fill_ndotl);

    // Stylized skin rim light.
    float ndotv = dot(N, V);
    float gloss_sum = clamp(dot(gloss.rgb, vec3(1.0)), 0.0, 0.35);
    float rim_up = clamp(N.y + 1.0, 0.0, 1.0);
    float rim_fresnel = clamp((clamp(1.0 - ndotv, 0.0, 1.0) - 0.35) * 1.90476, 0.0, 1.0);
    float rim_back = clamp(clamp(-ndotl * 4.0, 0.0, 1.0) + 0.5, 0.0, 1.0);
    float rim_scale = clamp(u_rim_strength * (u_rim_width / 1.5), 0.1, 2.0);
    float rim_factor = clamp((0.2 + gloss_sum * 0.2) * rim_up * rim_fresnel, 0.0, 1.0) * rim_back;
    vec3 rim_l = normalize(u_rim_dir);
    float rim_align = clamp(dot(N, rim_l) * 0.5 + 0.5, 0.25, 1.0);
    lit = mix(lit, (base_light + u_rim_color * rim_align) * rim_scale, rim_factor);

    lit += hemisphere_sky_reflection(N, V, gloss.rgb, gloss.a, u_sky_color, 0.35);

    if (u_has_emissive == 1) {
        lit += texture(u_emissive, v_uv0).rgb;
    }

    out_colour = vec4(linear_to_srgb(lit * u_exposure), alpha);
}
"#
);

/// `Garment` clothing and armor fragment shader (palette HSV/metallic/roughness
/// recolouring, 3-band metallic modulation, forward/backward pow(7) satin sheen,
/// Phong specular, rim light, and emissive).
pub const GARMENT_FRAGMENT: &str = concat!(
    r#"
"#,
    common_lighting_uniforms!(),
    r#"
uniform sampler2D u_palette_mask;
uniform int u_has_palette_mask;

uniform float u_metallic_factor;
uniform float u_roughness_factor;
uniform int u_diffuse_recolored;
uniform int u_has_primary_palette;
uniform int u_has_secondary_palette;
uniform vec4 u_pri_hsbc;
uniform vec3 u_pri_spec;
uniform vec3 u_pri_metal_spec;
uniform vec4 u_pri_car_paint;
uniform vec4 u_pri_metal_adj;
uniform vec4 u_pri_env_adj;
uniform vec4 u_sec_hsbc;
uniform vec3 u_sec_spec;
uniform vec3 u_sec_metal_spec;
uniform vec4 u_sec_car_paint;
uniform vec4 u_sec_metal_adj;
uniform vec4 u_sec_env_adj;
"#,
    common_glsl_helpers!(),
    r#"
vec3 rgb_to_hsl(vec3 c) {
    float maxc = max(c.r, max(c.g, c.b));
    float minc = min(c.r, min(c.g, c.b));
    float l = 0.5 * (maxc + minc);
    float d = maxc - minc;
    if (d < 1e-5) {
        return vec3(0.0, 0.0, l);
    }
    float s = l > 0.5 ? d / max(2.0 - maxc - minc, 1e-5) : d / max(maxc + minc, 1e-5);
    float h;
    if (maxc == c.r) {
        h = (c.g - c.b) / d + (c.g < c.b ? 6.0 : 0.0);
    } else if (maxc == c.g) {
        h = (c.b - c.r) / d + 2.0;
    } else {
        h = (c.r - c.g) / d + 4.0;
    }
    return vec3(h / 6.0, s, l);
}

float hue_to_rgb(float p, float q, float t) {
    float tt = fract(t);
    if (tt < 1.0 / 6.0) return p + (q - p) * 6.0 * tt;
    if (tt < 0.5) return q;
    if (tt < 2.0 / 3.0) return p + (q - p) * (2.0 / 3.0 - tt) * 6.0;
    return p;
}

vec3 hsl_to_rgb(vec3 hsl) {
    if (hsl.y <= 1e-5) {
        return vec3(hsl.z);
    }
    float q = hsl.z < 0.5
        ? hsl.z * (1.0 + hsl.y)
        : hsl.z + hsl.y - hsl.z * hsl.y;
    float p = 2.0 * hsl.z - q;
    return vec3(
        hue_to_rgb(p, q, hsl.x + 1.0 / 3.0),
        hue_to_rgb(p, q, hsl.x),
        hue_to_rgb(p, q, hsl.x - 1.0 / 3.0)
    );
}

vec3 apply_palette_hsbc(vec3 rgb_srgb, vec4 hsbc) {
    vec3 hsl = rgb_to_hsl(clamp(rgb_srgb, vec3(0.0), vec3(1.0)));
    float h = fract(hsl.x + hsbc.x);
    float s = clamp(pow(max(hsl.y, 1e-4), max(hsbc.y, 0.05)) * (1.0 - clamp(hsbc.y, 0.0, 0.99)), 0.0, 1.0);
    float con = max(hsbc.w, 0.05);
    float l = clamp(pow(max(hsl.z, 1e-4), con) * con + hsbc.z, 0.0, 1.0);
    return hsl_to_rgb(vec3(h, s, l));
}

void main() {
    vec4 texel = u_has_diffuse == 1
        ? texture(u_diffuse, v_uv0)
        : vec4(0.55, 0.55, 0.57, 1.0);
    vec4 mask = u_has_palette_mask == 1
        ? texture(u_palette_mask, v_uv0)
        : vec4(0.0);

    float mask_sum = mask.r + mask.g;
    float mask_amt = clamp(mask_sum, 0.0, 1.0);
    float pal_t = mask.g / (mask_sum + 1e-4);

    vec3 base_lin = max(texel.rgb, vec3(0.0)) * u_tint_color.rgb;
    if (u_diffuse_recolored == 0 && mask_amt > 0.0 && (u_has_primary_palette == 1 || u_has_secondary_palette == 1)) {
        vec4 p_hsbc = u_has_primary_palette == 1 ? u_pri_hsbc : vec4(0.0, 0.5, 0.0, 1.0);
        vec4 s_hsbc = u_has_secondary_palette == 1 ? u_sec_hsbc : p_hsbc;
        vec4 hsbc = mix(p_hsbc, s_hsbc, pal_t);
        vec3 srgb = linear_to_srgb(base_lin);
        vec3 shifted_srgb = apply_palette_hsbc(srgb, hsbc);
        base_lin = mix(base_lin, srgb_to_linear(shifted_srgb), mask_amt);
    }

    float alpha = texel.a * u_tint_color.a;
    if (u_cut > 0.0 && alpha < u_cut) {
        discard;
    }
    if (u_unlit == 1) {
        out_colour = vec4(linear_to_srgb(base_lin * u_exposure), alpha);
        return;
    }

    vec3 geom_N = normalize(v_normal);
    if (!gl_FrontFacing) {
        geom_N = -geom_N;
    }
    mat3 tbn = build_tbn(geom_N, v_tangent, v_world_pos, v_uv0);
    vec3 N = geom_N;
    if (u_has_normal == 1) {
        vec3 nsample = texture(u_normal, v_uv0).rgb * 2.0 - 1.0;
        N = normalize(tbn * nsample);
    }

    vec3 eye_vec = u_eye - v_world_pos;
    vec3 V = dot(eye_vec, eye_vec) > 1e-8 ? normalize(eye_vec) : vec3(0.0, 0.0, 1.0);

    float metallic = u_metallic_factor;
    float roughness = u_roughness_factor;
    if (u_has_roughness == 1) {
        vec4 mr = texture(u_roughness, v_uv0);
        roughness = mr.g;
        metallic = mr.b;
    } else if (mask_amt > 0.0 && (u_has_primary_palette == 1 || u_has_secondary_palette == 1)) {
        vec4 p_env = u_has_primary_palette == 1 ? u_pri_env_adj : vec4(0.0, 1.0, 0.0, 1.0);
        vec4 s_env = u_has_secondary_palette == 1 ? u_sec_env_adj : p_env;
        vec4 env_adj = mix(p_env, s_env, pal_t);
        metallic = clamp(env_adj.w * mask.b + env_adj.z, 0.0, 1.0) * mask_amt;
    }
    metallic = clamp(metallic, 0.0, 1.0);

    vec4 gloss;
    if (u_has_specular == 1) {
        gloss = texture(u_specular, v_uv0);
    } else {
        float gloss_a = clamp((1.0 - roughness) / 0.85, 0.0, 1.0);
        float spec_strength = clamp(mix(gloss_a * 0.20, 0.72, metallic), 0.0, 0.85);
        vec3 spec_col = mix(vec3(spec_strength), base_lin * spec_strength, metallic * 0.65);
        gloss = vec4(spec_col, gloss_a);
    }

    // Apply palette car-paint tint only when the diffuse was not already CPU-recolored
    // and metallic exceeds the 0.833 threshold (`((m_raw - 0.833) * 24.0) * car_p.w`).
    if (u_diffuse_recolored == 0
        && mask_amt > 0.0
        && (u_has_primary_palette == 1 || u_has_secondary_palette == 1))
    {
        vec4 p_env = u_has_primary_palette == 1 ? u_pri_env_adj : vec4(0.0, 1.0, 0.0, 1.0);
        vec4 s_env = u_has_secondary_palette == 1 ? u_sec_env_adj : p_env;
        vec4 env_adj = mix(p_env, s_env, pal_t);
        float m_raw = clamp(env_adj.w * mask.b + env_adj.z, 0.0, 1.0);
        vec4 car_p = mix(
            u_has_primary_palette == 1 ? u_pri_car_paint : vec4(0.0),
            u_has_secondary_palette == 1 ? u_sec_car_paint : vec4(0.0),
            pal_t
        );
        float cp_w = clamp((m_raw - 0.833) * 24.0, 0.0, 1.0) * car_p.w * mask_amt;
        if (cp_w > 0.0) {
            base_lin = mix(base_lin, srgb_to_linear(clamp(car_p.rgb, vec3(0.0), vec3(1.0))), cp_w);
        }
    }

    vec3 L = normalize(u_key_dir);
    float ndotl = dot(N, L);
    float ndotv = dot(N, V);
    float shadow_term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);

    // Garment forward & backward pow(7) satin/metallic sheen.
    vec3 H_fwd = normalize(L + V);
    float sheen_fwd = clamp(pow(max(abs(dot(N, H_fwd)), 1e-5), 7.0), 0.0, 1.0) * clamp(ndotl * 4.0, 0.0, 1.0);
    vec3 H_back = normalize(V - L);
    float sheen_back = clamp(pow(max(abs(dot(N, H_back)), 1e-5), 7.0), 0.0, 1.0) * clamp(-ndotl * 4.0, 0.0, 1.0);
    float sheen_t = clamp((ndotl + 0.125) * 4.0, 0.0, 1.0);
    float sheen_combined = mix(sheen_back, sheen_fwd, sheen_t);

    // Garment character rim base.
    float gloss_sum = clamp(dot(gloss.rgb, vec3(1.0)), 0.0, 0.35);
    float rim_up = clamp(N.y + 1.0, 0.0, 1.0);
    float rim_fresnel = clamp((clamp(1.0 - ndotv, 0.0, 1.0) - 0.25) * 1.6, 0.0, 1.0);
    float rim_base = clamp((0.2 + gloss_sum * 0.2) * rim_up * rim_fresnel, 0.0, 1.0);

    // Grazing metallic diffuse darkening & metallic rim suppression.
    float rim_inv = max(1.0 - 1.5 * rim_base, 0.0);
    float diff_dark = mix(1.0, rim_inv * rim_inv, clamp((metallic - 0.333) * 2.0, 0.0, 1.0));
    float metal_eff = metallic * max(1.0 - 2.0 * rim_base, 0.0);
    vec3 shaded_diffuse = base_lin * diff_dark;

    // 3-band (0.333 / 0.666) metallic modulation of ramp U & sheen.
    float s = clamp(sheen_combined, 0.0, 1.0);
    float band1 = clamp((metal_eff - 0.333) * 3.0, 0.0, 1.0);
    float band2 = clamp((metal_eff - 0.666) * 3.0, 0.0, 1.0);
    float ramp_u = mix(mix(ndotl, sheen_combined, band1), sheen_combined, band2);
    float lit_mod = mix(mix(1.0, mix(0.85, 1.0, s), band1), mix(0.5, 1.0, s), band2);
    float dark_mod = mix(mix(1.0, 0.85, band1), 0.5, band2);
    float sheen_mod = mix(dark_mod, lit_mod, clamp(ndotl * 2.0, 0.0, 1.0));

    vec3 ramp_col = eval_light_ramp(u_lightramp, u_has_lightramp, u_use_lightramp, ramp_u, shadow_term) * 1.05;
    float light_boost = shadow_term * 0.15 * clamp(ndotl, 0.0, 1.0) + 0.925;
    vec3 base_light = ramp_col * light_boost * sheen_mod * u_key_color;
    float shadow_lift = clamp(0.35 - ndotl, 0.0, 1.0)
        * (1.0 - clamp((metallic - 0.6666) * 6.0, 0.0, 1.0)) * 0.1125;
    vec3 eff_light = base_light + vec3(shadow_lift);

    // Phong specular (gloss.a * 64 + 1).
    float spec_shadow = clamp(shadow_term * 2.0 + 0.333, 0.0, 1.0);
    vec3 R = reflect(-L, N);
    float rdotv = clamp(dot(R, V), 1e-5, 1.0);
    float spec_term = pow(rdotv, gloss.a * 64.0 + 1.0);
    vec3 spec = (spec_shadow * gloss.rgb) * spec_term * clamp(ndotl * 6.0, 0.0, 1.0);

    vec3 fill_l = normalize(u_fill_dir);
    float fill_ndotl = clamp(dot(N, fill_l) * 0.5 + 0.5, 0.0, 1.0);
    vec3 amb = hemisphere_ambient(N, u_sky_color, u_ground_color);
    vec3 lit = (shaded_diffuse + spec) * eff_light + shaded_diffuse * (amb + u_fill_color * fill_ndotl);

    float rim_back = clamp(clamp(-ndotl * 4.0, 0.0, 1.0) + 0.5, 0.0, 1.0);
    float rim_scale = clamp(u_rim_strength * (u_rim_width / 1.5), 0.1, 2.0);
    vec3 rim_l = normalize(u_rim_dir);
    float rim_align = clamp(dot(N, rim_l) * 0.5 + 0.5, 0.25, 1.0);
    lit = mix(lit, (base_light + u_rim_color * rim_align) * rim_scale, rim_base * rim_back);

    lit += hemisphere_sky_reflection(N, V, gloss.rgb, gloss.a, u_sky_color, 0.35);

    if (u_has_emissive == 1) {
        lit += texture(u_emissive, v_uv0).rgb;
    }

    out_colour = vec4(linear_to_srgb(lit * u_exposure), alpha);
}
"#
);

/// `HairC` hair strand shader (wrapped NdotL, `directionMap` LUT + Kajiya-Kay
/// dual-lobe anisotropic specular, `haircolor` tint, rim, alpha test/blend).
pub const HAIR_C_FRAGMENT: &str = concat!(
    r#"
"#,
    common_lighting_uniforms!(),
    r#"
uniform sampler2D u_direction_map;
uniform sampler2D u_palette_mask;
uniform int u_has_direction_map;
uniform int u_has_palette_mask;
uniform vec3 u_hair_color;
uniform int u_has_hair_color;
uniform int u_diffuse_recolored;
"#,
    common_glsl_helpers!(),
    r#"
float kajiya_kay_spec(vec3 t_shift, vec3 h, float power) {
    float tdoth = dot(t_shift, h);
    float sinth = sqrt(max(1.0 - tdoth * tdoth, 1e-5));
    float dir_atten = smoothstep(-1.0, 0.0, tdoth);
    return dir_atten * pow(sinth, power);
}

void main() {
    vec4 texel = u_has_diffuse == 1
        ? texture(u_diffuse, v_uv0)
        : vec4(0.35, 0.25, 0.18, 1.0);
    vec3 base_lin = max(texel.rgb, vec3(0.0)) * u_tint_color.rgb;
    if (u_diffuse_recolored == 0 && u_has_hair_color == 1) {
        base_lin *= mix(vec3(1.0), u_hair_color, 0.65);
    }
    float alpha = texel.a * u_tint_color.a;
    if (u_cut > 0.0 && alpha < u_cut) {
        discard;
    }
    if (u_unlit == 1) {
        out_colour = vec4(linear_to_srgb(base_lin * u_exposure), alpha);
        return;
    }

    vec3 geom_N = normalize(v_normal);
    if (!gl_FrontFacing) {
        geom_N = -geom_N;
    }
    mat3 tbn = build_tbn(geom_N, v_tangent, v_world_pos, v_uv0);
    vec3 N = geom_N;
    if (u_has_normal == 1) {
        vec3 nsample = texture(u_normal, v_uv0).rgb * 2.0 - 1.0;
        N = normalize(tbn * nsample);
    }

    vec3 eye_vec = u_eye - v_world_pos;
    vec3 V = dot(eye_vec, eye_vec) > 1e-8 ? normalize(eye_vec) : vec3(0.0, 0.0, 1.0);

    vec4 gloss = u_has_specular == 1
        ? texture(u_specular, v_uv0)
        : vec4(0.32, 0.30, 0.28, 0.45);
    float palette_mask_b = u_has_palette_mask == 1 ? texture(u_palette_mask, v_uv0).b : 0.75;
    vec3 hair_tint = normalize(base_lin + vec3(0.05));

    vec3 L = normalize(u_key_dir);
    float ndotl_raw = dot(N, L);
    float ndotv = dot(N, V);

    // HairC wrapped NdotL and +0.5 terminator offset.
    float back_t = clamp(-ndotl_raw, 0.0, 1.0) * 0.5;
    float ndotl = mix((0.5 - 0.5 * ndotl_raw) * 0.65 + ndotl_raw, ndotl_raw, back_t);
    float shadow_term = clamp((ndotl + 0.5) * 6.0, 0.0, 1.0);

    vec3 ramp_col = eval_light_ramp(u_lightramp, u_has_lightramp, u_use_lightramp, ndotl, shadow_term) * 1.05;
    float light_boost = shadow_term * 0.15 * clamp(ndotl, 0.0, 1.0) + 0.925;
    vec3 base_light = ramp_col * light_boost * u_key_color;
    float shadow_lift = clamp(0.35 - ndotl, 0.0, 1.0) * 0.1125;
    vec3 eff_light = base_light + vec3(shadow_lift);

    // Dual anisotropic specular highlight: DirectionMap LUT + Kajiya-Kay dual lobe.
    vec3 H = normalize(L + V);
    vec3 strand_T = normalize(tbn[1]);
    vec3 t1 = normalize(strand_T + N * 0.12);
    vec3 t2 = normalize(strand_T - N * 0.18);
    float kk_primary = kajiya_kay_spec(t1, H, 28.0 + gloss.a * 48.0);
    float kk_secondary = kajiya_kay_spec(t2, H, 12.0 + gloss.a * 20.0);
    vec3 kk_spec = (gloss.rgb * kk_primary * 0.85 + hair_tint * gloss.rgb * kk_secondary * 0.45)
        * clamp(ndotl * 4.0 + 0.2, 0.0, 1.0);

    vec3 aniso_spec = kk_spec;
    if (u_has_direction_map == 1) {
        vec3 dir_lut = texture(u_direction_map, vec2(clamp(ndotl, 0.0, 1.0), clamp(ndotv, 0.0, 1.0))).rgb;
        vec3 dir_hi = clamp((clamp(dir_lut * dir_lut - vec3(0.025), vec3(0.0), vec3(1.0))) * 2.0, vec3(0.0), vec3(1.0));
        vec3 dir_soft = clamp((hair_tint + gloss.rgb) * dir_lut * 0.3333, vec3(0.0), vec3(1.0));
        aniso_spec = dir_hi * gloss.rgb + dir_soft + kk_spec * 0.35;
    }

    float spec_shadow = clamp(shadow_term * 2.0 + 0.333, 0.0, 1.0);
    vec3 R = reflect(-L, N);
    float rdotv = clamp(dot(R, V), 1e-5, 1.0);
    float spec_term = pow(rdotv, gloss.a * 64.0 + 1.0);
    vec3 phong_spec = (spec_shadow * gloss.rgb * hair_tint) * spec_term * clamp(ndotl * 6.0, 0.0, 1.0);
    float aniso_weight = u_has_direction_map == 1 ? palette_mask_b : 0.65;
    vec3 spec_total = mix(phong_spec, aniso_spec, aniso_weight);

    vec3 fill_l = normalize(u_fill_dir);
    float fill_ndotl = clamp(dot(N, fill_l) * 0.5 + 0.5, 0.0, 1.0);
    vec3 amb = hemisphere_ambient(N, u_sky_color, u_ground_color);
    vec3 base_col = base_lin * eff_light + base_lin * (amb + u_fill_color * fill_ndotl);

    // HairC rim light.
    float rim_scale = clamp(u_rim_strength * (u_rim_width / 1.5), 0.1, 2.0);
    vec3 rim_l = normalize(u_rim_dir);
    float rim_align = clamp(dot(N, rim_l) * 0.5 + 0.5, 0.25, 1.0);
    vec3 rim_color = (eff_light + u_rim_color * rim_align) * (vec3(0.75) + hair_tint * 0.5) * rim_scale;
    float gloss_sum = clamp(dot(gloss.rgb * gloss.a, vec3(1.0)), 0.0, 0.35);
    float rim_up = clamp(N.y + 1.0, 0.0, 1.0);
    float rim_fresnel = clamp((clamp(1.0 - ndotv, 0.0, 1.0) - 0.1) * 1.2903226, 0.0, 1.0);
    float rim_back = clamp(clamp(-ndotl * 4.0, 0.0, 1.0) + 0.5, 0.0, 1.0);
    float rim_factor = clamp((0.2 + gloss_sum * 0.2) * rim_up * rim_fresnel, 0.0, 1.0) * rim_back;
    base_col = mix(base_col, rim_color, rim_factor);

    vec3 lit = base_col + spec_total * eff_light;
    vec3 hair_gloss_sq = clamp(gloss.rgb * gloss.rgb * 0.25, vec3(0.0), vec3(1.0));
    lit += hemisphere_sky_reflection(N, V, hair_gloss_sq, gloss.a, u_sky_color, 0.35);

    if (u_has_emissive == 1) {
        lit += texture(u_emissive, v_uv0).rgb;
    }

    out_colour = vec4(linear_to_srgb(lit * u_exposure), alpha);
}
"#
);

/// `Eye` dual-normal iris/sclera/cornea shader.
pub const EYE_FRAGMENT: &str = concat!(
    r#"
"#,
    common_lighting_uniforms!(),
    r#"
uniform sampler2D u_raw_rotation;
uniform int u_has_raw_rotation;
uniform vec3 u_eye_color;
uniform int u_has_eye_color;
"#,
    common_glsl_helpers!(),
    r#"
void main() {
    vec4 texel = u_has_diffuse == 1
        ? texture(u_diffuse, v_uv0)
        : vec4(0.85, 0.85, 0.83, 1.0);
    vec3 base_lin = max(texel.rgb, vec3(0.0)) * u_tint_color.rgb;
    float alpha = texel.a * u_tint_color.a;
    if (u_cut > 0.0 && alpha < u_cut) {
        discard;
    }
    if (u_unlit == 1) {
        out_colour = vec4(linear_to_srgb(base_lin * u_exposure), alpha);
        return;
    }

    vec3 geom_N = normalize(v_normal);
    if (!gl_FrontFacing) {
        geom_N = -geom_N;
    }
    mat3 tbn = build_tbn(geom_N, v_tangent, v_world_pos, v_uv0);
    vec3 N_fwd = geom_N;
    vec3 N_inv = geom_N;
    float iris_mask = 0.0;
    if (u_has_raw_rotation == 1) {
        vec4 rot = texture(u_raw_rotation, v_uv0);
        float nx = rot.a * 2.0 - 1.0;
        float ny = -(rot.g * 2.0 - 1.0);
        float nz = sqrt(max(0.0, 1.0 - nx * nx - ny * ny));
        iris_mask = clamp((abs(nx) + abs(ny)) * 10.0, 0.0, 1.0);
        N_fwd = normalize(nx * tbn[0] + ny * tbn[1] + nz * geom_N);
        N_inv = normalize(-nx * tbn[0] - ny * tbn[1] + nz * geom_N);
    } else {
        float uv_r = length(v_uv0 - vec2(0.5));
        iris_mask = 1.0 - smoothstep(0.14, 0.24, uv_r);
        if (u_has_normal == 1) {
            vec3 nsample = texture(u_normal, v_uv0).rgb * 2.0 - 1.0;
            N_fwd = normalize(tbn * nsample);
            N_inv = normalize(tbn * vec3(-nsample.xy, nsample.z));
        }
    }

    if (u_has_eye_color == 1 && iris_mask > 0.01) {
        float luma = dot(base_lin, vec3(0.2126, 0.7152, 0.0722));
        vec3 tinted_iris = mix(base_lin, u_eye_color * max(luma * 1.4, 0.35), 0.35);
        base_lin = mix(base_lin, tinted_iris, iris_mask);
    }

    vec3 eye_vec = u_eye - v_world_pos;
    vec3 V = dot(eye_vec, eye_vec) > 1e-8 ? normalize(eye_vec) : vec3(0.0, 0.0, 1.0);
    vec4 gloss = u_has_specular == 1
        ? texture(u_specular, v_uv0)
        : vec4(0.35, 0.35, 0.35, 0.65);

    vec3 L = normalize(u_key_dir);
    float ndotl_fwd_raw = dot(N_fwd, L);
    float ndotl_inv_raw = dot(N_inv, L);
    float ndotl_fwd_half = ndotl_fwd_raw * 0.5 + 0.5;
    float ndotl_fwd = mix(ndotl_fwd_raw, ndotl_fwd_half, 0.35);
    float ndotl_inv = mix(ndotl_inv_raw, ndotl_inv_raw * 0.5 + 0.5, 0.35);
    float shadow_term = clamp((ndotl_inv + 0.1) * 6.0, 0.0, 1.0);

    vec3 ramp_col = eval_light_ramp(u_lightramp, u_has_lightramp, u_use_lightramp, ndotl_inv, shadow_term);
    vec3 eff_eye_light = ramp_col * u_key_color + hemisphere_ambient(N_fwd, u_sky_color, u_ground_color) * 0.5;
    vec3 diff_light = eff_eye_light + vec3(0.3);
    vec3 spec_light = eff_eye_light + vec3(0.2);

    // Iris inner highlight (pow 9.0 via reflect(-N_fwd, N_inv)).
    vec3 R_iris = reflect(-N_fwd, N_inv);
    vec3 iris_spec = base_lin * gloss.rgb * 1.2 * (iris_mask * 2.5 + 0.5)
        * pow(clamp(dot(R_iris, V), 1e-5, 1.0), 9.0)
        * clamp(ndotl_fwd * 6.0, 0.0, 1.0);

    // Corneal wet glint (pow 25.0).
    vec3 L_cornea = normalize(V * 0.6 + L * vec3(0.4, 0.2, 0.4));
    vec3 R_cornea = reflect(-L_cornea, N_fwd);
    float cornea_gate = clamp(mix(ndotl_fwd, ndotl_fwd_half, 0.5) * 6.0, 0.0, 1.0);
    float cornea_glint = pow(clamp(dot(R_cornea, V), 1e-5, 1.0), 25.0)
        * (iris_mask * 1.1 + 0.15)
        * cornea_gate;

    vec3 lit = base_lin * diff_light + spec_light * (iris_spec + vec3(cornea_glint));
    lit += hemisphere_sky_reflection(N_fwd, V, vec3(0.35), 0.85, u_sky_color, 0.45);

    out_colour = vec4(linear_to_srgb(lit * u_exposure), alpha);
}
"#
);

/// `Uber` general PBR / alpha-cutout / two-sided / unlit / emissive shader.
pub const UBER_FRAGMENT: &str = concat!(
    r#"
"#,
    common_lighting_uniforms!(),
    r#"
uniform float u_metallic_factor;
uniform float u_roughness_factor;
"#,
    common_glsl_helpers!(),
    r#"
void main() {
    vec4 texel = u_has_diffuse == 1
        ? texture(u_diffuse, v_uv0)
        : vec4(0.62, 0.60, 0.57, 1.0);
    vec3 base_lin = max(texel.rgb, vec3(0.0)) * u_tint_color.rgb;
    float alpha = texel.a * u_tint_color.a;
    if (u_cut > 0.0 && alpha < u_cut) {
        discard;
    }
    if (u_unlit == 1) {
        vec3 unlit_col = base_lin;
        if (u_has_emissive == 1) {
            unlit_col += texture(u_emissive, v_uv0).rgb;
        }
        out_colour = vec4(linear_to_srgb(unlit_col * u_exposure), alpha);
        return;
    }

    vec3 geom_N = normalize(v_normal);
    if (!gl_FrontFacing) {
        geom_N = -geom_N;
    }
    mat3 tbn = build_tbn(geom_N, v_tangent, v_world_pos, v_uv0);
    vec3 N = geom_N;
    if (u_has_normal == 1) {
        vec3 nsample = texture(u_normal, v_uv0).rgb * 2.0 - 1.0;
        N = normalize(tbn * nsample);
    }

    vec3 eye_vec = u_eye - v_world_pos;
    vec3 V = dot(eye_vec, eye_vec) > 1e-8 ? normalize(eye_vec) : vec3(0.0, 0.0, 1.0);

    float roughness = u_has_roughness == 1 ? texture(u_roughness, v_uv0).g : u_roughness_factor;
    float metallic = u_has_roughness == 1 ? texture(u_roughness, v_uv0).b : u_metallic_factor;
    metallic = clamp(metallic, 0.0, 1.0);

    vec4 gloss;
    if (u_has_specular == 1) {
        gloss = texture(u_specular, v_uv0);
    } else {
        float gloss_a = clamp((1.0 - roughness) / 0.85, 0.0, 1.0);
        float spec_strength = clamp(mix(gloss_a * 0.20, 0.72, metallic), 0.0, 0.85);
        gloss = vec4(mix(vec3(spec_strength), base_lin * spec_strength, metallic * 0.65), gloss_a);
    }

    vec3 L = normalize(u_key_dir);
    float ndotl = dot(N, L);
    float shadow_term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);

    vec3 ramp_col = eval_light_ramp(u_lightramp, u_has_lightramp, u_use_lightramp, ndotl, shadow_term) * 1.05;
    float light_boost = shadow_term * 0.15 * clamp(ndotl, 0.0, 1.0) + 0.925;
    vec3 base_light = ramp_col * light_boost * u_key_color;

    float spec_shadow = clamp(shadow_term * 2.0 + 0.3333, 0.0, 1.0);
    vec3 R = reflect(-L, N);
    float rdotv = clamp(dot(R, V), 1e-5, 1.0);
    float spec_term = pow(rdotv, gloss.a * 63.0 + 1.0);
    vec3 spec = base_light * (spec_shadow * gloss.rgb) * spec_term;

    vec3 fill_l = normalize(u_fill_dir);
    float fill_ndotl = clamp(dot(N, fill_l) * 0.5 + 0.5, 0.0, 1.0);
    vec3 amb = hemisphere_ambient(N, u_sky_color, u_ground_color);
    vec3 lit = base_lin * base_light + spec + base_lin * (amb + u_fill_color * fill_ndotl);

    // Uber stylized rim light.
    float ndotv = dot(N, V);
    float rim_gloss = clamp(dot(gloss.rgb, vec3(0.5)), 0.0, 1.0) * 0.6 + 0.06;
    float rim_up = clamp(1.1 - N.y * N.y, 0.0, 1.0);
    float rim_fresnel = clamp((0.5 - abs(ndotv)) * 2.5, 0.0, 1.0);
    float rim_factor = abs(ndotv) <= 1.0 ? rim_fresnel * rim_gloss * rim_up : 0.0;
    vec3 rim_l = normalize(u_rim_dir);
    float rim_align = clamp(dot(N, rim_l) * 0.5 + 0.5, 0.25, 1.0);
    lit = mix(lit, base_light + u_rim_color * rim_align, rim_factor * clamp(u_rim_strength, 0.2, 1.5));

    lit += hemisphere_sky_reflection(N, V, gloss.rgb, gloss.a, u_sky_color, 0.30);

    // Dynamic per-pixel contrast curve.
    float gamma = 1.08 - 0.13 * (ndotl * shadow_term);
    lit = pow(max(lit, vec3(1e-5)), vec3(gamma));

    if (u_has_emissive == 1) {
        lit += texture(u_emissive, v_uv0).rgb;
    }

    out_colour = vec4(linear_to_srgb(lit * u_exposure), alpha);
}
"#
);

/// Vertex shader for lightsaber blade core & outer aura capsules.
pub const SABER_BLADE_VERTEX: &str = r#"
layout(location = 0) in vec3 a_position;
layout(location = 1) in vec3 a_normal;
layout(location = 2) in vec2 a_uv0;

uniform mat4 u_model;
uniform mat4 u_view_proj;

out vec3 v_world_pos;
out vec3 v_normal;
out vec2 v_uv0;

void main() {
    vec4 world_pos = u_model * vec4(a_position, 1.0);
    v_world_pos = world_pos.xyz;
    v_normal = normalize(mat3(u_model) * a_normal);
    v_uv0 = a_uv0;
    gl_Position = u_view_proj * world_pos;
}
"#;

/// Fragment shader for lightsaber blade inner core and outer crystal aura.
pub const SABER_BLADE_FRAGMENT: &str = r#"
in vec3 v_world_pos;
in vec3 v_normal;
in vec2 v_uv0;

uniform vec3 u_eye;
uniform vec3 u_core_color;
uniform vec3 u_glow_color;
uniform float u_is_glow_pass;

out vec4 out_colour;

void main() {
    vec3 n = normalize(v_normal);
    vec3 eye_vec = u_eye - v_world_pos;
    vec3 v = dot(eye_vec, eye_vec) > 1e-8 ? normalize(eye_vec) : vec3(0.0, 0.0, 1.0);
    float ndotv = clamp(abs(dot(n, v)), 1e-5, 1.0);

    // Subtle tip taper along capsule longitudinal coordinate v_uv0.y in [0, 1].
    float tip_fade = smoothstep(1.0, 0.88, v_uv0.y);

    if (u_is_glow_pass > 0.5) {
        float radial = pow(ndotv, 2.1);
        float alpha = radial * (0.55 + 0.45 * tip_fade) * 0.72;
        vec3 col = mix(u_glow_color, u_core_color, pow(ndotv, 4.0) * 0.45) * 1.35;
        out_colour = vec4(clamp(col, vec3(0.0), vec3(1.0)), clamp(alpha, 0.0, 1.0));
    } else {
        float core_edge = pow(ndotv, 0.35);
        vec3 col = mix(u_glow_color, u_core_color, core_edge) * (1.15 * tip_fade + 0.25);
        out_colour = vec4(clamp(col, vec3(0.0), vec3(1.0)), 1.0);
    }
}
"#;

/// Vertex shader for the radial studio/hangar platform disc under the character.
pub const PLATFORM_DISC_VERTEX: &str = r#"
layout(location = 0) in vec3 a_position;
layout(location = 1) in vec2 a_uv0;

uniform mat4 u_model;
uniform mat4 u_view_proj;

out vec2 v_uv0;

void main() {
    v_uv0 = a_uv0;
    gl_Position = u_view_proj * u_model * vec4(a_position, 1.0);
}
"#;

/// Fragment shader for the subtle radial ground platform disc under character feet.
pub const PLATFORM_DISC_FRAGMENT: &str = r#"
in vec2 v_uv0;

uniform vec3 u_platform_color;

out vec4 out_colour;

void main() {
    vec2 centered = v_uv0 * 2.0 - 1.0;
    float r = length(centered);
    if (r > 1.0) {
        discard;
    }

    // Soft outer fade + subtle inner tech ring + dark contact shadow near center.
    float outer_fade = 1.0 - smoothstep(0.62, 1.0, r);
    float d1 = (r - 0.76) * 28.0;
    float d2 = (r - 0.50) * 36.0;
    float ring1 = exp(-(d1 * d1)) * 0.38;
    float ring2 = exp(-(d2 * d2)) * 0.16;
    float shadow = exp(-r * r * 6.5) * 0.48;

    vec3 base = u_platform_color * (0.28 + ring1 + ring2) * (1.0 - shadow * 0.75);
    float alpha = clamp(outer_fade * 0.65 + ring1 + ring2 + shadow * 0.35, 0.0, 0.85);
    out_colour = vec4(base, alpha);
}
"#;

/// Fullscreen quad vertex shader shared by backdrop gradient and blit passes.
pub const FULLSCREEN_QUAD_VERTEX: &str = r#"
layout(location = 0) in vec2 a_position;
out vec2 v_uv;
void main() {
    v_uv = a_position * 0.5 + 0.5;
    gl_Position = vec4(a_position, 0.0, 1.0);
}
"#;

/// Backdrop gradient fragment shader driven by the active [`ScenePreset`].
pub const BACKDROP_FRAGMENT: &str = r#"
in vec2 v_uv;

uniform vec3 u_backdrop_top;
uniform vec3 u_backdrop_bottom;

out vec4 out_colour;

void main() {
    float t = smoothstep(0.0, 1.0, v_uv.y);
    vec2 centered = v_uv - vec2(0.5);
    float vignette = 1.0 - dot(centered, centered) * 0.42;
    vec3 col = mix(u_backdrop_bottom, u_backdrop_top, t) * clamp(vignette, 0.65, 1.0);
    out_colour = vec4(col, 1.0);
}
"#;

/// Offscreen FBO blit fragment shader.
pub const BLIT_FRAGMENT: &str = r#"
in vec2 v_uv;
uniform sampler2D u_image;
out vec4 out_colour;
void main() {
    out_colour = texture(u_image, v_uv);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_shader_programs_have_valid_headers_and_entrypoints() {
        for kind in ShaderProgramKind::ALL {
            let (vert, frag) = kind.sources();
            for embedded in [false, true] {
                let v_full = assemble_shader(embedded, vert);
                let f_full = assemble_shader(embedded, frag);
                let expected_prefix = if embedded {
                    "#version 300 es"
                } else {
                    "#version 330 core"
                };
                assert!(
                    v_full.starts_with(expected_prefix),
                    "{kind:?} vertex missing header"
                );
                assert!(
                    f_full.starts_with(expected_prefix),
                    "{kind:?} fragment missing header"
                );
                assert!(
                    v_full.contains("void main()"),
                    "{kind:?} vertex missing main()"
                );
                assert!(
                    f_full.contains("void main()"),
                    "{kind:?} fragment missing main()"
                );
                assert!(
                    !v_full.contains("u_bones[192]"),
                    "{kind:?} must not use monolithic non-UBO 192-bone array"
                );
                assert!(
                    !v_full.contains("out_colour") && f_full.contains("out_colour"),
                    "{kind:?} stage output mismatch"
                );
            }
        }
    }

    #[test]
    fn skinned_vertex_shader_uses_std140_bone_palette_ubo() {
        assert!(SKINNED_MESH_VERTEX.contains("layout(std140) uniform BonePalette"));
        assert!(SKINNED_MESH_VERTEX.contains(&format!("mat4 u_bones[{MAX_BONE_PALETTE}]")));
        assert!(!SKINNED_MESH_VERTEX.contains("uniform mat4 u_bones"));
    }

    #[test]
    fn scene_presets_produce_finite_normalized_lighting() {
        for preset in ScenePreset::ALL {
            let lighting = lighting_for_preset(preset);
            assert!(lighting.is_finite(), "{preset:?} has non-finite values");
            assert_eq!(lighting.preset, preset);
            for dir in [lighting.key_dir, lighting.fill_dir, lighting.rim_dir] {
                let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
                assert!(
                    (len - 1.0).abs() < 1e-4,
                    "{preset:?} light dir not unit length: {len}"
                );
            }
            assert!(lighting.exposure > 0.0);
        }
    }

    #[test]
    fn garment_car_paint_is_gated_on_unrecolored_diffuse_and_metallic_threshold() {
        assert!(GARMENT_FRAGMENT.contains("u_diffuse_recolored == 0"));
        assert!(GARMENT_FRAGMENT.contains("u_pri_car_paint"));
        assert!(GARMENT_FRAGMENT.contains("0.833"));
    }
}
