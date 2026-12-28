// Shared SWTOR Shader Model 3.0 lighting math for OpenHero.
//
// Implements the exact gamma-space ramp lighting, Phong specular, stylized rim
// light, hemisphere sky reflection, per-pixel contrast curve, and additive
// local light formulas documented in `docs/SHADER-LIGHTING-MATH-SPEC.md`.

#define_import_path viewer::swtor_lighting

#import bevy_pbr::{
    clustered_forward as clustering,
    mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
    mesh_view_bindings as view_bindings,
    mesh_view_types,
    pbr_types::PbrInput,
    shadow_sampling,
    shadows,
}
#import bevy_render::maths::orthonormalize
#ifdef DEPTH_PREPASS
#ifndef PREPASS_PIPELINE
#import bevy_pbr::{
    prepass_utils::prepass_depth,
    view_transformations::depth_ndc_to_view_z,
}
#endif
#endif
#import viewer::swtor_tex::{tex_level, tex_load}

// A material's texture and sampler, as `swtor_tex.wgsl` takes them.
#ifdef BINDLESS
alias SwtorTexture = u32;
alias SwtorSampler = u32;
#else
alias SwtorTexture = texture_2d<f32>;
alias SwtorSampler = sampler;
#endif

const SWTOR_MIN_RETURN_COLOR: vec3<f32> = vec3<f32>(0.005882, 0.005882, 0.005882);

const VOGEL_7: array<vec2<f32>, 7> = array<vec2<f32>, 7>(
    vec2<f32>(0.2672612, 0.0000000),
    vec2<f32>(-0.3413355, 0.3126912),
    vec2<f32>(0.0522469, -0.5953261),
    vec2<f32>(0.4302312, 0.5611605),
    vec2<f32>(-0.7895272, -0.1396563),
    vec2<f32>(0.7479091, -0.4757586),
    vec2<f32>(-0.2501610, 0.9305863),
);

const VOGEL_3: array<vec2<f32>, 3> = array<vec2<f32>, 3>(
    vec2<f32>(0.4082483, 0.0000000),
    vec2<f32>(-0.5213985, 0.4776438),
    vec2<f32>(0.0798084, -0.9093756),
);

const VOGEL_4: array<vec2<f32>, 4> = array<vec2<f32>, 4>(
    vec2<f32>(0.3535534, 0.0000000),
    vec2<f32>(-0.4515444, 0.4136516),
    vec2<f32>(0.0691161, -0.7875424),
    vec2<f32>(0.5691424, 0.7423455),
);

fn swtor_linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let clamped = max(c, vec3<f32>(0.0));
    let lo = clamped * 12.92;
    let hi = 1.055 * pow(clamped, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, clamped <= vec3<f32>(0.0031308));
}

fn swtor_srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let clamped = max(c, vec3<f32>(0.0));
    let lo = clamped / 12.92;
    let hi = pow((clamped + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, clamped <= vec3<f32>(0.04045));
}

/// Recovers SWTOR gloss color (`rgb`) and gloss exponent channel (`a` in 0..1)
/// from Bevy's `PbrInput` metallic-roughness parameters using a pre-converted
/// `base_srgb` color.
fn swtor_extract_gloss_srgb(pbr_input: PbrInput, base_srgb: vec3<f32>) -> vec4<f32> {
    let gloss_a = clamp((1.0 - pbr_input.material.perceptual_roughness) / 0.85, 0.0, 1.0);
    let metallic = clamp(pbr_input.material.metallic, 0.0, 1.0);
    // Keep matte non-metallic surfaces (bark, stone, grass, robes, skin) free
    // of artificial specular floor so sky reflection and rim do not wash them out.
    let spec_strength = clamp(mix(gloss_a * 0.20, 0.72, metallic), 0.0, 0.85);
    let gloss_rgb = mix(vec3<f32>(spec_strength), base_srgb * spec_strength, metallic * 0.65);
    return vec4<f32>(gloss_rgb, gloss_a);
}

/// Recovers SWTOR gloss color (`rgb`) and gloss exponent channel (`a` in 0..1)
/// from Bevy's `PbrInput` metallic-roughness parameters.
fn swtor_extract_gloss(pbr_input: PbrInput) -> vec4<f32> {
    let base_srgb = swtor_linear_to_srgb(pbr_input.material.base_color.rgb);
    return swtor_extract_gloss_srgb(pbr_input, base_srgb);
}

/// Kaplanyan/Toksvig geometric normal derivative specular anti-aliasing cap.
fn swtor_specular_aa_max_power(N: vec3<f32>) -> f32 {
    let dndx = dpdx(N);
    let dndy = dpdy(N);
    let variance = dot(dndx, dndx) + dot(dndy, dndy);
    let kernel_roughness2 = min(variance * 0.25, 0.18);
    return max(1.0, 2.0 / max(kernel_roughness2, 1e-4) - 2.0);
}

/// Reads the shared 64x4 SWTOR ramp texture at the exact shader UV:
/// `u = ndotl * 0.484375 + 0.5`, `v = shadow * 0.5 + 0.25`.
fn swtor_sample_ramp(
    ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
    ndotl: f32,
    shadow: f32,
) -> vec3<f32> {
    let u = clamp(ndotl * 0.484375 + 0.5, 0.015625, 0.984375);
    // Row 0 (center v = 0.125) holds the shadowed ramp, row 1 (v = 0.375) holds
    // the mid-shadow ramp, row 2 (v = 0.625) holds the fully lit ramp, and
    // row 3 holds packed room parameters.
    let v = (clamp(shadow, 0.0, 1.0) * 2.0 + 0.5) / 4.0;
    return tex_level(ramp_tex, ramp_samp, vec2<f32>(u, v), 0.0).rgb;
}

/// Reads packed room lighting parameters from row 3 of the shared 64x4 ramp image:
/// `x` = rim strength (`advEnviroLightingParams.y`),
/// `y` = hemisphere sky reflection (`advEnviroLightingParams.z`),
/// `z` = diffuse light multiplier, `w` = 1.0 if custom room ramp is loaded.
fn swtor_read_room_params(ramp_tex: SwtorTexture) -> vec4<f32> {
    let p = tex_load(ramp_tex, vec2<i32>(0, 3));
    return vec4<f32>(p.x * 4.0, p.y * 4.0, p.z * 4.0, p.w);
}

/// Reads the room's primary diffuse light tint from texel `(1, 3)` of the ramp image.
fn swtor_read_diffuse_tint(ramp_tex: SwtorTexture) -> vec3<f32> {
    let c = tex_load(ramp_tex, vec2<i32>(1, 3));
    return max(c.rgb, vec3<f32>(0.05));
}

/// Resolves the per-room primary light direction (`xyz`) and `SampleShadows`
/// flag (`w` > 0.5) from row 3 of `ramp_tex` (`texel (6, 3).w` = `use_room_dir`,
/// `texel (7, 3)` = `(dir * 0.5 + 0.5, sample_shadows)`).
fn swtor_resolve_world_room_light(
    ramp_tex: SwtorTexture,
    use_room_dir: f32,
    fallback_dir: vec3<f32>,
    global_casts_shadows: bool,
) -> vec4<f32> {
    var sample_shadows = select(0.0, 1.0, global_casts_shadows);
    var dir = fallback_dir;
    if use_room_dir > 0.5 {
        let t7 = tex_load(ramp_tex, vec2<i32>(7, 3));
        if t7.w > 0.5 {
            sample_shadows = select(0.0, 1.0, global_casts_shadows);
        } else {
            let raw_dir = t7.xyz * 2.0 - vec3<f32>(1.0);
            let len_sq = dot(raw_dir, raw_dir);
            dir = select(vec3<f32>(0.0, 1.0, 0.0), raw_dir * inverseSqrt(len_sq), len_sq > 1e-4);
            sample_shadows = 0.0;
        }
    }
    return vec4<f32>(dir, sample_shadows);
}

/// How much of the primary light the scrolling clouds let through at this
/// pixel. It scales the whole shadow term, and stays 1 unless the material's
/// shader calls [`swtor_set_sun_mask`].
var<private> swtor_sun_mask: f32 = 1.0;

/// The environment reflection of this pixel in sRGB, before the light weighs
/// it. It stays black unless the material's shader calls
/// [`swtor_set_reflection`].
var<private> swtor_reflection: vec3<f32> = vec3<f32>(0.0);

fn swtor_set_sun_mask(mask: f32) {
    swtor_sun_mask = mask;
}

fn swtor_set_reflection(reflection: vec3<f32>) {
    swtor_reflection = reflection;
}

/// The curved ambient occlusion of this pixel. It stays 1 unless the
/// material's shader calls [`swtor_set_occlusion`], because terrain, ice and
/// vegetation take none.
var<private> swtor_occlusion: f32 = 1.0;

fn swtor_set_occlusion(ao: f32) {
    swtor_occlusion = ao;
}

/// The scrolling light mask (`texture_scrolling_map` weighed by the squared
/// channels of `mask_scrolling_map`) from the room's lighting texels, the
/// same ones the characters read. A room whose scheme has the mask off costs
/// one texel load and gives 1. The `MINSPEC` tier has no mask.
fn swtor_world_sun_mask(
    lighting_tex: SwtorTexture,
    world_pos: vec3<f32>,
    cloud_tex: SwtorTexture,
    cloud_samp: SwtorSampler,
    cloud_mask_tex: SwtorTexture,
) -> f32 {
#ifdef MINSPEC
    return 1.0;
#else
    if tex_load(lighting_tex, vec2<i32>(16, 0)).x < 0.5 {
        return 1.0;
    }
    let offset = tex_load(lighting_tex, vec2<i32>(14, 0));
    let params = tex_load(lighting_tex, vec2<i32>(15, 0));
    let uv_cloud = fract((world_pos.xz * params.x + offset.xy) * 0.0625) * 16.0;
    let uv_mask = fract((world_pos.xz * params.y + offset.zw) * 0.0625) * 16.0;
    let cloud = tex_level(cloud_tex, cloud_samp, uv_cloud, 0.0);
    var weight = tex_level(cloud_mask_tex, cloud_samp, uv_mask, 0.0) + vec4<f32>(0.00392157);
    weight = weight * weight;
    weight = weight / max(dot(weight, vec4<f32>(1.0)), 1e-5);
    let mask = clamp(params.z * dot(cloud, weight) + params.w, 0.0, 1.0);
#ifdef SCREEN_SPACE_AMBIENT_OCCLUSION
    // The game's ambient-occlusion variants never let the mask go below 0.1.
    return max(0.1, mask);
#else
    return mask;
#endif
#endif
}

fn swtor_rotate_by_quat(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

/// The room's environment map in sRGB along the world direction `dir`, at the
/// game's level of detail. `w` is 0 when the view has no environment map.
fn swtor_world_environment(dir: vec3<f32>, raw_lod: f32) -> vec4<f32> {
#ifdef ENVIRONMENT_MAP
    if view_bindings::light_probes.view_cubemap_index < 0 {
        return vec4<f32>(0.0);
    }
    var sample_dir = swtor_rotate_by_quat(view_bindings::light_probes.view_rotation, dir);
    sample_dir.z = -sample_dir.z;
#ifdef MULTIPLE_LIGHT_PROBES_IN_ARRAY
    let cube = view_bindings::light_probes.view_cubemap_index;
    let max_mip = f32(max(textureNumLevels(view_bindings::specular_environment_maps[cube]), 1u) - 1u);
    let env = textureSampleLevel(
        view_bindings::specular_environment_maps[cube],
        view_bindings::environment_map_sampler,
        sample_dir,
        clamp(raw_lod, 0.0, max_mip),
    ).rgb;
#else
    let max_mip = f32(view_bindings::light_probes.smallest_specular_mip_level_for_view);
    let env = textureSampleLevel(
        view_bindings::specular_environment_map,
        view_bindings::environment_map_sampler,
        sample_dir,
        clamp(raw_lod, 0.0, max_mip),
    ).rgb;
#endif
    return vec4<f32>(swtor_linear_to_srgb(clamp(env, vec3<f32>(0.0), vec3<f32>(1.0))), 1.0);
#else
    return vec4<f32>(0.0);
#endif
}

/// The environment reflection of the world shaders. `rgb` is the reflection
/// in sRGB before the light weighs it, and `w` scales the diffuse colour.
///
/// `params` is the material's `(ReflectionIntensity, ReflectionBlurIntensity,
/// ReflectionContrast, ReflectionSpecInfluence)`. The intensity is not capped
/// at 1 where it scales the reflection. `mask` is the diffuse map's alpha,
/// and `dir` the world direction to sample, which is `reflect(-V, N)` for
/// every shader but `Ice`.
fn swtor_world_reflection(
    N: vec3<f32>,
    V: vec3<f32>,
    dir: vec3<f32>,
    gloss: vec4<f32>,
    mask: f32,
    params: vec4<f32>,
) -> vec4<f32> {
    let a = clamp(mask, 0.0, 1.0);
    if a <= 0.0 || params.x <= 0.0 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let gloss_sat = clamp(gloss, vec4<f32>(0.0), vec4<f32>(1.0));
    let env = swtor_world_environment(dir, 7.0 * (1.0 - gloss_sat.a * clamp(params.y, 0.0, 1.0)));
    if env.w <= 0.0 {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let contrast = clamp(params.z, 0.0, 1.0);
    let luma = dot(env.rgb, vec3<f32>(0.3, 0.59, 0.11));
    let grey = clamp((1.0 + contrast * (luma - 2.0)) / (1.0001 - contrast), 0.0, 1.0);
    let colour = mix(env.rgb, vec3<f32>(grey), contrast);

    let up = a * clamp(N.y * 0.75 + 0.85, 0.0, 1.0);
    let up2 = up * up;
    let edge = clamp(up * (1.6 - 0.6 * a), 0.0, 1.0);
    let ndotv = clamp(dot(N, V), 0.0, 1.0);
    let fresnel = mix(edge, up2 * up2 * up, ndotv * ndotv);

    let tint = mix(vec3<f32>(1.0), gloss_sat.rgb, clamp(params.w, 0.0, 1.0));
    let reflection = clamp(fresnel * tint * colour * params.x, vec3<f32>(0.0), vec3<f32>(1.0));
    let keep = 1.0 - fresnel * clamp(params.x, 0.0, 1.0) * fresnel * tint.r;
    return vec4<f32>(reflection, keep);
}

/// Evaluates SWTOR's `Uber#firstPass` lighting for the primary directional light.
fn swtor_uber_directional(
    N: vec3<f32>,
    V: vec3<f32>,
    L: vec3<f32>,
    shadow_vis: f32,
    diffuse_srgb: vec3<f32>,
    gloss: vec4<f32>,
    diffuse_light_color: vec3<f32>,
    ambient_srgb: vec3<f32>,
    rim_scale: f32,
    sky_refl_scale: f32,
    spec_power_scale: f32,
    max_spec_power: f32,
    apply_contrast_gamma: bool,
    ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
) -> vec3<f32> {
    let ndotl = dot(N, L);
    let term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
    let shadow_term = shadow_vis * term;

    // The brightness and the occlusion factors are the ones the character
    // copy of this function uses. With no occlusion the brightness is 1.05.
    let ao = swtor_occlusion;
    let bz = (0.5 + 0.5 * clamp(ndotl, 0.0, 1.0)) * (0.7 - 0.7 * ao) + ao;
    let bright = ((1.0 - bz) * max(shadow_term - 0.15, 0.0) + bz) * (1.0 + 0.05 * ao);
    let ramp_col = swtor_sample_ramp(ramp_tex, ramp_samp, ndotl, shadow_term * ao) * bright;
    let light_boost = shadow_term * 0.15 * clamp(ndotl, 0.0, 1.0) + 0.925;
    let base_light = ramp_col * light_boost * diffuse_light_color;

    // Phong specular (`Uber`: `G.a * 63 + 1`, characters: `G.a * 64 + 1`).
    let spec_shadow = clamp(shadow_term * 2.0 + 0.3333, 0.0, 1.0) * ao;
    let R = reflect(-L, N);
    let rdotv = clamp(dot(R, V), 0.0, 1.0);
    let spec_power = min(gloss.a * spec_power_scale + 1.0, max_spec_power);
    let spec_term = pow(rdotv, spec_power);
    let spec = base_light * (spec_shadow * gloss.rgb) * spec_term;

    var lit = diffuse_srgb * base_light + spec;

#ifndef MINSPEC
    // Stylized rim light (`Uber#firstPass`).
    let ndotv = dot(N, V);
    let rim_gloss = clamp(dot(gloss.rgb, vec3<f32>(0.5)), 0.0, 1.0) * 0.6 + 0.06;
    let rim_up = clamp(1.1 - N.y * N.y, 0.0, 1.0);
    let rim_fresnel = clamp((0.5 - abs(ndotv)) * 2.5, 0.0, 1.0);
    let rim_factor = select(0.0, ao * ao * rim_fresnel * rim_gloss * rim_up, abs(ndotv) <= 1.0);
    lit = mix(lit, base_light * rim_scale, rim_factor);

    // Hemisphere sky reflection (`advEnviroLightingParams.z`).
    let VR = reflect(-V, N);
    let sky_y = normalize(VR).y * 0.5 + 0.5;
    let sky_power = gloss.a * 16.0 + 3.0;
    let gloss_sat = clamp(gloss.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * ao;
    let gloss_att = 1.0 - dot(gloss_sat, vec3<f32>(0.4, 0.5, 0.1)) * 0.6;
    lit = lit + base_light * gloss_att * gloss_sat * pow(abs(sky_y), sky_power) * sky_refl_scale;
#endif

    // Ambient fill.
    lit = lit + diffuse_srgb * ambient_srgb * (0.25 + 0.75 * ao);

    // The environment reflection takes the light's colour in shadow and is
    // shown as it is in full light.
    lit = lit + swtor_reflection * mix(base_light, vec3<f32>(1.0), shadow_term);

    // Dynamic per-pixel contrast curve (`Uber` and `TerrainAntiTile`).
    if apply_contrast_gamma {
        let gamma = 1.08 - 0.13 * (ndotl * shadow_term);
        lit = pow(max(lit, vec3<f32>(1e-5)), vec3<f32>(gamma));
    }

    return lit;
}

/// Evaluates one SWTOR additive local light (`Uber` non-firstPass).
fn swtor_uber_local_light(
    N: vec3<f32>,
    V: vec3<f32>,
    L: vec3<f32>,
    atten: f32,
    shadow_vis: f32,
    diffuse_srgb: vec3<f32>,
    gloss: vec4<f32>,
    light_color_srgb: vec3<f32>,
    spec_power_scale: f32,
    max_spec_power: f32,
    apply_contrast_gamma: bool,
    ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
) -> vec3<f32> {
    if atten < 0.0078125 {
        return vec3<f32>(0.0);
    }
    let ndotl = dot(N, L);
    let term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
    let shadow_term = shadow_vis * term;

    // Local `.lit` lamps in SWTOR carry their own illumination ramp (baked into
    // `light_color_srgb` from `lamp.profile`). Use a gentle 0.10 back-fill so
    // overlapping atrium lamps do not wash out shadows behind walls.
    let lamp_ramp = mix(0.10, 1.0, clamp(ndotl * 0.5 + 0.5, 0.0, 1.0));
    let wrap_back = clamp(clamp(-0.25 - ndotl, 0.0, 1.0) + shadow_term, 0.0, 1.0) * 0.45;
    let light_boost = 0.5 + shadow_term * 0.15 * clamp(ndotl, 0.0, 1.0) + wrap_back;
    let eff_light = vec3<f32>(lamp_ramp * 1.05 * light_boost) * light_color_srgb * atten;

    if dot(vec3<f32>(1.0), eff_light) < 0.0078125 {
        return vec3<f32>(0.0);
    }

    let spec_shadow = clamp(shadow_term * 2.0 + 0.3333, 0.0, 1.0);
    let R = reflect(-L, N);
    let rdotv = clamp(dot(R, V), 0.0, 1.0);
    let spec_power = min(gloss.a * spec_power_scale + 1.0, max_spec_power);
    let spec_term = pow(rdotv, spec_power);
    let spec = eff_light * (spec_shadow * gloss.rgb) * spec_term;

    var lit = diffuse_srgb * eff_light + spec;

    // Local light rim (`Uber` uses fixed 1.5 multiplier).
    let ndotv = dot(N, V);
    let rim_gloss = clamp(dot(gloss.rgb, vec3<f32>(0.5)), 0.0, 1.0) * 0.6 + 0.15;
    let rim_up = clamp(1.1 - N.y * N.y, 0.0, 1.0);
    let rim_fresnel = clamp((0.5 - abs(ndotv)) * 2.5, 0.0, 1.0);
    let rim_factor = select(0.0, rim_fresnel * rim_gloss * rim_up, abs(ndotv) <= 1.0);
    lit = mix(lit, eff_light * 1.5, rim_factor);

    if apply_contrast_gamma {
        let gamma = 1.08 - 0.13 * (ndotl * shadow_term);
        lit = pow(max(lit, vec3<f32>(1e-5)), vec3<f32>(gamma));
    }

    return lit;
}

/// Interleaved Gradient Noise in `[0, 1)`.
fn swtor_ign(frag_coord_xy: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(frag_coord_xy, vec2<f32>(0.06711056, 0.00583715))));
}

/// Computes an Interleaved Gradient Noise rotation `(cos, sin)` for shadow PCF.
fn swtor_shadow_dither_xy(frag_coord_xy: vec2<f32>) -> vec2<f32> {
    let angle = swtor_ign(frag_coord_xy) * 6.2831853;
    return vec2<f32>(cos(angle), sin(angle));
}

/// 4-tap IGN-rotated hardware PCF for indoor spot light shadows, transforming
/// `world_position` into spot shadow UV/depth once and applying rotated
/// `VOGEL_4` offsets directly in shadow-map UV space.
fn swtor_fetch_spot_shadow_pcf4(
    light_id: u32,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    shadow_map_near_z: f32,
    frag_coord_xy: vec2<f32>,
    _to_light_dir: vec3<f32>,
    dist: f32,
) -> f32 {
    let light = &view_bindings::clustered_lights.data[light_id];
    let surface_to_light = (*light).position_radius.xyz - world_position.xyz;

    var spot_dir = vec3<f32>((*light).light_custom_data.x, 0.0, (*light).light_custom_data.y);
    spot_dir.y = sqrt(max(0.0, 1.0 - spot_dir.x * spot_dir.x - spot_dir.z * spot_dir.z));
    if ((*light).flags & mesh_view_types::POINT_LIGHT_FLAGS_SPOT_LIGHT_Y_NEGATIVE) != 0u {
        spot_dir.y = -spot_dir.y;
    }

    let fwd = -spot_dir;
    let distance_to_light = dot(fwd, surface_to_light);
    let to_light_len_sq = dot(surface_to_light, surface_to_light);
    let to_light_norm = surface_to_light * inverseSqrt(max(to_light_len_sq, 1e-6));
    let offset_position = -surface_to_light
        + ((*light).shadow_depth_bias * to_light_norm)
        + (world_normal * (*light).shadow_normal_bias) * distance_to_light;

    let light_inv_rot = orthonormalize(fwd);
    let projected_position = offset_position * light_inv_rot;
    let neg_z = -projected_position.z;
    if neg_z <= 1e-4 {
        return 1.0;
    }
    let f_div_minus_z = 1.0 / max((*light).spot_light_tan_angle * neg_z, 1e-4);
    let shadow_xy_ndc = projected_position.xy * f_div_minus_z;
    let base_uv = shadow_xy_ndc * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
    let depth = shadow_map_near_z / neg_z;
    let array_index = i32(light_id) + view_bindings::lights.spot_light_shadowmap_offset;

    let rot = swtor_shadow_dither_xy(frag_coord_xy);
    let world_radius = clamp(dist * 0.0025, 0.004, 0.022);
    let dims = vec2<f32>(textureDimensions(view_bindings::directional_shadow_textures));
    let uv_texel = 1.0 / max(dims.x, 1.0);
    let uv_radius = clamp(world_radius * 0.5 * abs(f_div_minus_z), uv_texel * 1.25, uv_texel * 4.5);

    var sum: f32 = 0.0;
    for (var i: u32 = 0u; i < 4u; i = i + 1u) {
        let d = VOGEL_4[i];
        let rd = vec2<f32>(d.x * rot.x - d.y * rot.y, d.x * rot.y + d.y * rot.x) * uv_radius;
        sum = sum + shadow_sampling::sample_shadow_map_hardware(base_uv + rd, depth, array_index);
    }
    return sum * 0.25;
}

/// Evaluates all clustered point and spot lights using SWTOR's exact additive
/// local-light math and Bevy's shadow maps.
fn swtor_evaluate_local_lights(
    in: PbrInput,
    N: vec3<f32>,
    V: vec3<f32>,
    diffuse_srgb: vec3<f32>,
    gloss: vec4<f32>,
    view_z: f32,
    spec_power_scale: f32,
    max_spec_power: f32,
    apply_contrast_gamma: bool,
    fully_fogged: bool,
    ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
) -> vec3<f32> {
    let cluster_index = clustering::view_fragment_cluster_index(
        in.frag_coord.xy,
        view_z,
        in.is_orthographic,
    );
    let ranges = clustering::unpack_clusterable_object_index_ranges(cluster_index);
    var total = vec3<f32>(0.0);
    // How many lamps reach this pixel, each counting from 0 at the edge of
    // its range to 1 a little way in, for the fill-lamp cap below.
    var reach: f32 = 0.0;

    // Point lights.
    for (var i: u32 = ranges.first_point_light_index_offset;
            i < ranges.first_spot_light_index_offset;
            i = i + 1u) {
        let light_id = clustering::get_clusterable_object_id(i);
        let light = &view_bindings::clustered_lights.data[light_id];
        let to_light = (*light).position_radius.xyz - in.world_position.xyz;
        let dist_sq = dot(to_light, to_light);
        let inv_range_sq = (*light).color_inverse_square_range.w;
        let range_factor = clamp(1.0 - dist_sq * inv_range_sq, 0.0, 1.0);
        // SWTOR local lights use a smooth [0..1] falloff curve over [0..range]
        // (`lightFalloffMapSampler`) with no 1/(d^2 + 1) inverse-square decay.
        let atten = range_factor * range_factor;
        if atten < 0.0078125 {
            continue;
        }
        reach = reach + smoothstep(0.0, 0.1, atten);
        let L = to_light * inverseSqrt(max(dist_sq, 1e-6));
        var shadow: f32 = 1.0;
        if !fully_fogged
                && dot(N, L) > -0.1
                && (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                && ((*light).flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
            shadow = shadows::fetch_point_shadow(light_id, in.world_position, in.world_normal, in.frag_coord.xy);
        }
        // Normalize Bevy candela (`lamp_lumens / 4pi`) back to SWTOR lamp intensity.
        let raw_col = (*light).color_inverse_square_range.rgb * 0.000014;
        let light_col = clamp(swtor_linear_to_srgb(raw_col), vec3<f32>(0.0), vec3<f32>(1.5));
        total = total + swtor_uber_local_light(
            N, V, L, atten, shadow, diffuse_srgb, gloss, light_col,
            spec_power_scale, max_spec_power, apply_contrast_gamma, ramp_tex, ramp_samp,
        );
    }

    // Spot lights.
    for (var i: u32 = ranges.first_spot_light_index_offset;
            i < ranges.first_reflection_probe_index_offset;
            i = i + 1u) {
        let light_id = clustering::get_clusterable_object_id(i);
        let light = &view_bindings::clustered_lights.data[light_id];
        let to_light = (*light).position_radius.xyz - in.world_position.xyz;
        let dist_sq = dot(to_light, to_light);
        let inv_range_sq = (*light).color_inverse_square_range.w;
        let range_factor = clamp(1.0 - dist_sq * inv_range_sq, 0.0, 1.0);
        let dist_atten = range_factor * range_factor;
        if dist_atten < 0.0078125 {
            continue;
        }
        let L = to_light * inverseSqrt(max(dist_sq, 1e-6));

        // Reconstruct spot direction from Bevy's packed light_custom_data.xy.
        let dir_x = (*light).light_custom_data.x;
        let dir_z = (*light).light_custom_data.y;
        let dir_y_sq = max(1.0 - dir_x * dir_x - dir_z * dir_z, 0.0);
        var dir_y = sqrt(dir_y_sq);
        if ((*light).flags & mesh_view_types::POINT_LIGHT_FLAGS_SPOT_LIGHT_Y_NEGATIVE) != 0u {
            dir_y = -dir_y;
        }
        let spot_dir = vec3<f32>(dir_x, dir_y, dir_z);
        let cd = dot(-spot_dir, L);
        let cone_atten = clamp(cd * (*light).light_custom_data.z + (*light).light_custom_data.w, 0.0, 1.0);
        let atten = dist_atten * cone_atten * cone_atten;
        if atten < 0.0078125 {
            continue;
        }
        reach = reach + smoothstep(0.0, 0.1, atten);

        var shadow: f32 = 1.0;
        if !fully_fogged
                && dot(N, L) > -0.1
                && (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                && ((*light).flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
            shadow = swtor_fetch_spot_shadow_pcf4(
                light_id,
                in.world_position,
                in.world_normal,
                (*light).shadow_map_near_z,
                in.frag_coord.xy,
                L,
                sqrt(max(dist_sq, 1e-6)),
            );
        }
        let raw_col = (*light).color_inverse_square_range.rgb * 0.000014;
        let light_col = clamp(swtor_linear_to_srgb(raw_col), vec3<f32>(0.0), vec3<f32>(1.5));
        total = total + swtor_uber_local_light(
            N, V, L, atten, shadow, diffuse_srgb, gloss, light_col,
            spec_power_scale, max_spec_power, apply_contrast_gamma, ramp_tex, ramp_samp,
        );
    }

    // A room whose placed fill lamps all reach the same floor (the Jedi
    // Temple's atrium holds nineteen, each meant as a soft fill) is not lit by
    // their plain sum: past six lamps on one pixel their share is scaled so
    // the sum stays that of six. [verify] against the game's own lamp cap.
    //
    // The count is the lamps that reach this pixel, not the lamps listed for
    // the pixel's light cluster, and not their summed falloff either: the
    // atrium's lamps each reach its floor at a third of their strength, so
    // their falloffs never add up to six and nothing was scaled. A
    // cluster's list holds every lamp whose range touches any part of the
    // cluster's screen tile, so it changes from tile to tile, and scaling by
    // it drew the tile grid as bright and dark squares on interior walls.
    return total * min(1.0, 6.0 / max(reach, 1.0));
}

/// Samples one directional shadow cascade with an IGN-rotated 7-tap Vogel-disk
/// hardware PCF kernel.
fn swtor_sample_cascade_pcf7(
    light_id: u32,
    cascade_index: u32,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    frag_coord_xy: vec2<f32>,
) -> f32 {
    let light = &view_bindings::lights.directional_lights[light_id];
    let cascade = &(*light).cascades[cascade_index];
    let texel_size = (*cascade).texel_size;

    let normal_offset = (*light).shadow_normal_bias * texel_size * world_normal;
    let depth_offset = (*light).shadow_depth_bias * (*light).direction_to_light;
    let offset_pos = vec4<f32>(world_position.xyz + normal_offset + depth_offset, world_position.w);

    let light_local = shadows::world_to_directional_light_local(light_id, cascade_index, offset_pos);
    if light_local.w == 0.0 {
        return 1.0;
    }

    let array_index = i32((*light).depth_texture_base_index + cascade_index);
    let rot = swtor_shadow_dither_xy(frag_coord_xy);

    let dims = vec2<f32>(textureDimensions(view_bindings::directional_shadow_textures));
    let uv_texel = 1.0 / max(dims, vec2<f32>(1.0));
    let res_scale = clamp(dims.x / 1024.0, 1.0, 1.5);
    let base_uv = light_local.xy;
    let depth = light_local.z;
    let radius = uv_texel * (2.25 * res_scale);

    var sum: f32 = 0.0;
    for (var i: u32 = 0u; i < 7u; i = i + 1u) {
        let d = VOGEL_7[i];
        let rd = vec2<f32>(d.x * rot.x - d.y * rot.y, d.x * rot.y + d.y * rot.x);
        sum = sum + shadow_sampling::sample_shadow_map_hardware(base_uv + rd * radius, depth, array_index);
    }
    return sum * 0.14285714;
}

/// Samples one directional shadow cascade with an IGN-rotated 3-tap Vogel-disk
/// hardware PCF kernel (cascade 1 on Medium/High).
fn swtor_sample_cascade_pcf3(
    light_id: u32,
    cascade_index: u32,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    frag_coord_xy: vec2<f32>,
) -> f32 {
    let light = &view_bindings::lights.directional_lights[light_id];
    let cascade = &(*light).cascades[cascade_index];
    let texel_size = (*cascade).texel_size;

    let normal_offset = (*light).shadow_normal_bias * texel_size * world_normal;
    let depth_offset = (*light).shadow_depth_bias * (*light).direction_to_light;
    let offset_pos = vec4<f32>(world_position.xyz + normal_offset + depth_offset, world_position.w);

    let light_local = shadows::world_to_directional_light_local(light_id, cascade_index, offset_pos);
    if light_local.w == 0.0 {
        return 1.0;
    }

    let array_index = i32((*light).depth_texture_base_index + cascade_index);
    let rot = swtor_shadow_dither_xy(frag_coord_xy);

    let dims = vec2<f32>(textureDimensions(view_bindings::directional_shadow_textures));
    let uv_texel = 1.0 / max(dims, vec2<f32>(1.0));
    let res_scale = clamp(dims.x / 1024.0, 1.0, 1.5);
    let base_uv = light_local.xy;
    let depth = light_local.z;
    let radius = uv_texel * (1.75 * res_scale);

    var sum: f32 = 0.0;
    for (var i: u32 = 0u; i < 3u; i = i + 1u) {
        let d = VOGEL_3[i];
        let rd = vec2<f32>(d.x * rot.x - d.y * rot.y, d.x * rot.y + d.y * rot.x);
        sum = sum + shadow_sampling::sample_shadow_map_hardware(base_uv + rd * radius, depth, array_index);
    }
    return sum * 0.33333334;
}

/// Samples one directional shadow cascade with a 1-tap hardware 2x2 PCF lookup.
fn swtor_sample_cascade_pcf1(
    light_id: u32,
    cascade_index: u32,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
) -> f32 {
    let light = &view_bindings::lights.directional_lights[light_id];
    let cascade = &(*light).cascades[cascade_index];
    let texel_size = (*cascade).texel_size;

    let normal_offset = (*light).shadow_normal_bias * texel_size * world_normal;
    let depth_offset = (*light).shadow_depth_bias * (*light).direction_to_light;
    let offset_pos = vec4<f32>(world_position.xyz + normal_offset + depth_offset, world_position.w);

    let light_local = shadows::world_to_directional_light_local(light_id, cascade_index, offset_pos);
    if light_local.w == 0.0 {
        return 1.0;
    }

    let array_index = i32((*light).depth_texture_base_index + cascade_index);
    return shadow_sampling::sample_shadow_map_hardware(light_local.xy, light_local.z, array_index);
}

fn swtor_sample_cascade_by_tier(
    light_id: u32,
    cascade_index: u32,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    frag_coord_xy: vec2<f32>,
    quality_tier: u32,
) -> f32 {
#ifdef MINSPEC
    return swtor_sample_cascade_pcf1(light_id, cascade_index, world_position, world_normal);
#else
    if cascade_index == 0u || (cascade_index == 1u && quality_tier >= 2u) {
        return swtor_sample_cascade_pcf7(
            light_id, cascade_index, world_position, world_normal, frag_coord_xy,
        );
    }
    if (cascade_index == 1u && quality_tier >= 1u) || (cascade_index >= 2u && quality_tier >= 2u) {
        return swtor_sample_cascade_pcf3(
            light_id, cascade_index, world_position, world_normal, frag_coord_xy,
        );
    }
    return swtor_sample_cascade_pcf1(light_id, cascade_index, world_position, world_normal);
#endif
}

/// Fetches directional shadow visibility using tiered IGN-rotated Vogel-disk PCF
/// (High: 7/7/3/3 taps, Medium: 7/3/1/1 taps, Low: 7/1/1/1 taps),
/// smooth cascade overlap blending on near cascades, and outer 22% fade-out.
fn swtor_fetch_directional_shadow_tiered(
    light_id: u32,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    view_z: f32,
    frag_coord_xy: vec2<f32>,
    quality_tier: u32,
) -> f32 {
    let light = &view_bindings::lights.directional_lights[light_id];
    let n_cascades = (*light).num_cascades;
    if n_cascades == 0u {
        return 1.0;
    }
    let max_dist = (*light).cascades[n_cascades - 1u].far_bound;
    let depth = -view_z;
    if depth >= max_dist {
        return 1.0;
    }

    var shadow: f32 = 1.0;
    var c_idx: u32 = n_cascades;
    for (var i: u32 = 0u; i < n_cascades; i = i + 1u) {
        if depth < (*light).cascades[i].far_bound {
            c_idx = i;
            break;
        }
    }
    if c_idx < n_cascades {
        shadow = swtor_sample_cascade_by_tier(
            light_id, c_idx, world_position, world_normal, frag_coord_xy, quality_tier,
        );
        let next_idx = c_idx + 1u;
        if next_idx < n_cascades
            && (c_idx == 0u || (c_idx == 1u && quality_tier >= 1u) || (c_idx == 2u && quality_tier >= 2u))
        {
            let this_far = (*light).cascades[c_idx].far_bound;
            let next_near = (1.0 - (*light).cascades_overlap_proportion) * this_far;
            if depth >= next_near {
                let blend_t = clamp((depth - next_near) / max(this_far - next_near, 1e-4), 0.0, 1.0);
                let next_s = swtor_sample_cascade_by_tier(
                    light_id, next_idx, world_position, world_normal, frag_coord_xy, quality_tier,
                );
                shadow = mix(shadow, next_s, blend_t);
            }
        }
    }

    let fade_start = max_dist * 0.78;
    let fade_t = smoothstep(fade_start, max_dist, depth);
    return mix(shadow, 1.0, fade_t);
}

/// Default Medium-tier directional shadow fetch preserving the 5-argument signature.
fn swtor_fetch_directional_shadow(
    light_id: u32,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    view_z: f32,
    frag_coord_xy: vec2<f32>,
) -> f32 {
    let light = &view_bindings::lights.directional_lights[light_id];
    let n_cascades = (*light).num_cascades;
    if n_cascades == 0u {
        return 1.0;
    }
    let max_dist = (*light).cascades[n_cascades - 1u].far_bound;
    let depth = -view_z;
    if depth >= max_dist {
        return 1.0;
    }
    var shadow: f32 = 1.0;
    var c_idx: u32 = n_cascades;
    for (var i: u32 = 0u; i < n_cascades; i = i + 1u) {
        if depth < (*light).cascades[i].far_bound {
            c_idx = i;
            break;
        }
    }
    if c_idx < n_cascades {
#ifdef MINSPEC
        shadow = swtor_sample_cascade_pcf1(light_id, c_idx, world_position, world_normal);
#else
        if c_idx == 0u {
            shadow = swtor_sample_cascade_pcf7(
                light_id, c_idx, world_position, world_normal, frag_coord_xy,
            );
        } else if c_idx == 1u {
            shadow = swtor_sample_cascade_pcf3(
                light_id, c_idx, world_position, world_normal, frag_coord_xy,
            );
        } else {
            shadow = swtor_sample_cascade_pcf1(light_id, c_idx, world_position, world_normal);
        }
        let next_idx = c_idx + 1u;
        if next_idx < n_cascades && c_idx < 2u {
            let this_far = (*light).cascades[c_idx].far_bound;
            let next_near = (1.0 - (*light).cascades_overlap_proportion) * this_far;
            if depth >= next_near {
                let blend_t = clamp((depth - next_near) / max(this_far - next_near, 1e-4), 0.0, 1.0);
                let next_s = swtor_sample_cascade_by_tier(
                    light_id, next_idx, world_position, world_normal, frag_coord_xy, 1u,
                );
                shadow = mix(shadow, next_s, blend_t);
            }
        }
#endif
    }
    let fade_start = max_dist * 0.78;
    let fade_t = smoothstep(fade_start, max_dist, depth);
    return mix(shadow, 1.0, fade_t);
}

/// 6-step screen-space contact shadow raymarch along `L` using the depth prepass.
fn swtor_contact_shadow(
    world_pos: vec3<f32>,
    L: vec3<f32>,
    ndotl: f32,
    shadow: f32,
    view_z: f32,
    frag_coord_xy: vec2<f32>,
    quality_tier: u32,
) -> f32 {
#ifdef DEPTH_PREPASS
#ifndef PREPASS_PIPELINE
#ifndef MINSPEC
    let depth = -view_z;
    if quality_tier == 0u || ndotl <= 0.0 || shadow <= 0.05 || depth > 20.0 {
        return 1.0;
    }
    let jitter = swtor_ign(frag_coord_xy);
    let max_ray_len = 0.25;
    let thickness = 0.12;
    let clip_start = view_bindings::view.clip_from_world * vec4<f32>(world_pos, 1.0);
    let clip_end = view_bindings::view.clip_from_world * vec4<f32>(world_pos + L * max_ray_len, 1.0);
    for (var i: u32 = 0u; i < 6u; i = i + 1u) {
        let t = (f32(i) + 0.25 + jitter * 0.5) * (1.0 / 6.0);
        let clip = mix(clip_start, clip_end, t);
        if clip.w <= 0.0 {
            continue;
        }
        let ndc = clip.xyz / clip.w;
        let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if uv.x <= 0.0 || uv.x >= 1.0 || uv.y <= 0.0 || uv.y >= 1.0 {
            continue;
        }
        let sample_frag_xy = view_bindings::view.main_pass_viewport.xy + uv * view_bindings::view.main_pass_viewport.zw;
        let scene_ndc = prepass_depth(vec4<f32>(sample_frag_xy, 0.0, 1.0), 0u);
        let scene_z = depth_ndc_to_view_z(scene_ndc);
        let ray_z = depth_ndc_to_view_z(ndc.z);
        let delta = scene_z - ray_z;
        if delta > 0.008 && delta < thickness {
            let fade = smoothstep(14.0, 20.0, depth);
            return mix(0.35, 1.0, fade);
        }
    }
#endif
#endif
#endif
    return 1.0;
}

/// Picks the primary directional light index from Bevy's extracted directional
/// light array (which is in arbitrary ECS order), preferring the shadow-casting
/// sun/key light and falling back to the brightest directional light.
fn swtor_primary_dir_light_index(n_dir: u32) -> u32 {
    var best_idx: u32 = 0u;
    var best_score: f32 = -1.0;
    for (var i: u32 = 0u; i < n_dir; i = i + 1u) {
        let dl = &view_bindings::lights.directional_lights[i];
        let luma = dot((*dl).color.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        let casts_shadow = ((*dl).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
        let score = luma + select(0.0, 1e9, casts_shadow);
        if score > best_score {
            best_score = score;
            best_idx = i;
        }
    }
    return best_idx;
}

/// Evaluates SWTOR's two-color sky-elevation distance fog from cached row-3 texels.
/// Returns `vec4(fog_color_srgb, fog_amt)`.
fn swtor_eval_fog(
    world_pos: vec3<f32>,
    t2: vec4<f32>,
    t3: vec4<f32>,
    t4: vec4<f32>,
    t5: vec4<f32>,
    t6: vec4<f32>,
) -> vec4<f32> {
    if t6.y < 0.5 {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }
    let cam_pos = view_bindings::view.world_position;
    let delta = world_pos - cam_pos;
    let dist = length(delta);

    let fog_start = max(t5.x * 512.0, 1.0);
    let fog_ramp = max(t5.y * 1024.0, 1.0);
    let fog_min = t3.w;
    let fog_max = t4.w;
    let fog_span = max(fog_max - fog_min, 0.0);

    var fog_amt = clamp(dist / fog_start, 0.0, 1.0) * fog_min
        + clamp((dist - fog_start) / fog_ramp, 0.0, 1.0) * fog_span;

    let is_two_color = t2.w > 0.5;
    let colors_start = t5.z * 512.0;
    let colors_end = max(t5.w * 1024.0, colors_start + 1.0);
    let color_t = clamp((dist - colors_start) / (colors_end - colors_start), 0.0, 1.0);
    var fog_col = select(t2.rgb, mix(t2.rgb, t3.rgb, color_t), is_two_color);

    if is_two_color {
        let sky_boost = t6.x * 2.0;
        let sky_t = clamp(((world_pos.y - cam_pos.y) * 1.75) / max(dist, 0.001), 0.0, 1.0);
        fog_col = mix(fog_col, t4.rgb, sky_t);
        fog_amt = clamp(fog_amt * (1.0 + sky_t * sky_boost), 0.0, 1.0);
    }

    return vec4<f32>(fog_col, clamp(fog_amt, 0.0, 1.0));
}

/// Fast check whether `world_pos` is completely obscured by room distance fog
/// (`fog_amt >= 0.999`), allowing callers to skip local-light loops.
fn swtor_is_fully_fogged(world_pos: vec3<f32>, ramp_tex: SwtorTexture) -> bool {
    let t6 = tex_load(ramp_tex, vec2<i32>(6, 3));
    if t6.y < 0.5 {
        return false;
    }
    let t4 = tex_load(ramp_tex, vec2<i32>(4, 3));
    if t4.w < 0.999 {
        return false;
    }
    let t2 = tex_load(ramp_tex, vec2<i32>(2, 3));
    let t3 = tex_load(ramp_tex, vec2<i32>(3, 3));
    let t5 = tex_load(ramp_tex, vec2<i32>(5, 3));
    return swtor_eval_fog(world_pos, t2, t3, t4, t5, t6).w >= 0.999;
}

/// Applies SWTOR's exact two-color sky-elevation distance fog (`Uber#firstPass`).
/// Returns `vec4(fogged_srgb, fog_amt)` so callers can attenuate post-fog emissive
/// by `clamp(1.4 - fog_amt, 0.0, 1.0)`.
fn swtor_apply_fog(
    lit_srgb: vec3<f32>,
    world_pos: vec3<f32>,
    ramp_tex: SwtorTexture,
) -> vec4<f32> {
    let t6 = tex_load(ramp_tex, vec2<i32>(6, 3));
    if t6.y < 0.5 {
        return vec4<f32>(lit_srgb, 0.0);
    }
    let t2 = tex_load(ramp_tex, vec2<i32>(2, 3));
    let t3 = tex_load(ramp_tex, vec2<i32>(3, 3));
    let t4 = tex_load(ramp_tex, vec2<i32>(4, 3));
    let t5 = tex_load(ramp_tex, vec2<i32>(5, 3));
    let fog = swtor_eval_fog(world_pos, t2, t3, t4, t5, t6);
    return vec4<f32>(mix(lit_srgb, fog.rgb, fog.w), fog.w);
}

/// Evaluates the full SWTOR `Uber` lighting model (primary directional light +
/// clustered local lights + two-color sky-elevation fog + black-floor lift +
/// post-fog HDR emissive) and returns linear RGB ready for post-processing.
fn apply_swtor_uber_lighting(
    in: PbrInput,
    ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
    spec_power_scale: f32,
    apply_contrast_gamma: bool,
) -> vec4<f32> {
    let N = normalize(in.N);
    let V = normalize(in.V);
    let diffuse_srgb = swtor_linear_to_srgb(in.material.base_color.rgb);
    let gloss = swtor_extract_gloss_srgb(in, diffuse_srgb);
    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z,
    ), in.world_position);
    let fog = swtor_prepare_fog(in.world_position.xyz, ramp_tex);
    return swtor_uber_lighting(
        in, ramp_tex, ramp_samp, spec_power_scale, apply_contrast_gamma, true, vec3<f32>(0.0),
        fog, N, V, diffuse_srgb, gloss, view_z,
    );
}

/// [`apply_swtor_uber_lighting`] with the local lamps' light, in sRGB, worked
/// out by the caller.
fn apply_swtor_uber_lighting_with_lamps(
    in: PbrInput,
    ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
    spec_power_scale: f32,
    apply_contrast_gamma: bool,
    local_srgb: vec3<f32>,
) -> vec4<f32> {
    let N = normalize(in.N);
    let V = normalize(in.V);
    let diffuse_srgb = swtor_linear_to_srgb(in.material.base_color.rgb);
    let gloss = swtor_extract_gloss_srgb(in, diffuse_srgb);
    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z,
    ), in.world_position);
    let fog = swtor_prepare_fog(in.world_position.xyz, ramp_tex);
    return swtor_uber_lighting(
        in, ramp_tex, ramp_samp, spec_power_scale, apply_contrast_gamma, false, local_srgb,
        fog, N, V, diffuse_srgb, gloss, view_z,
    );
}

/// [`apply_swtor_uber_lighting_with_lamps`] reusing fog parameters and
/// surface inputs already prepared by the caller.
fn apply_swtor_uber_lighting_with_lamps_and_fog(
    in: PbrInput,
    ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
    spec_power_scale: f32,
    apply_contrast_gamma: bool,
    local_srgb: vec3<f32>,
    fog: SwtorPreparedFog,
    N: vec3<f32>,
    V: vec3<f32>,
    diffuse_srgb: vec3<f32>,
    gloss: vec4<f32>,
    view_z: f32,
) -> vec4<f32> {
    return swtor_uber_lighting(
        in, ramp_tex, ramp_samp, spec_power_scale, apply_contrast_gamma, false, local_srgb,
        fog, N, V, diffuse_srgb, gloss, view_z,
    );
}

/// The three above: the local lamps are worked out here when `clustered_lamps`,
/// and are `lamps_srgb` otherwise.
fn swtor_uber_lighting(
    in: PbrInput,
    ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
    spec_power_scale: f32,
    apply_contrast_gamma: bool,
    clustered_lamps: bool,
    lamps_srgb: vec3<f32>,
    fog: SwtorPreparedFog,
    N: vec3<f32>,
    V: vec3<f32>,
    diffuse_srgb: vec3<f32>,
    gloss: vec4<f32>,
    view_z: f32,
) -> vec4<f32> {
    let max_spec_power = swtor_specular_aa_max_power(N);

    // Cache row-3 ramp loads once per fragment.
    let p0 = tex_load(ramp_tex, vec2<i32>(0, 3));
    let room_params = vec4<f32>(p0.x * 4.0, p0.y * 4.0, p0.z * 4.0, p0.w);
    let t2 = fog.t2;
    let t3 = fog.t3;
    let t4 = fog.t4;
    let t5 = fog.t5;
    let t6 = fog.t6;
    let quality_tier = select(1u, select(0u, 2u, t6.z > 0.75), t6.z > 0.1);
    let rim_scale = select(1.0, room_params.x, room_params.w > 0.5);
    let sky_refl_scale = select(0.35, room_params.y, room_params.w > 0.5);
    let fog_cached = fog.fog_cached;
    var fog_val = fog.fog_val;
    let fully_fogged = fog.fully_fogged;

    let ambient_srgb = swtor_linear_to_srgb(view_bindings::lights.ambient_color.rgb * 0.0012);
    let n_dir = view_bindings::lights.n_directional_lights;

    var lit_srgb = vec3<f32>(0.0);
    if !fully_fogged {
        if n_dir > 0u {
            let key_idx = swtor_primary_dir_light_index(n_dir);
            let key = &view_bindings::lights.directional_lights[key_idx];
            let global_dir = normalize((*key).direction_to_light);
            let global_casts_shadows =
                ((*key).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
            let room_light =
                swtor_resolve_world_room_light(ramp_tex, t6.w, global_dir, global_casts_shadows);
            let L = room_light.xyz;
            let ndotl = dot(N, L);
            let term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
            var shadow: f32 = 1.0;
            if term > 0.0 && swtor_sun_mask > 0.0
                    && (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                    && room_light.w > 0.5 {
                shadow = swtor_fetch_directional_shadow_tiered(
                    key_idx, in.world_position, in.world_normal, view_z, in.frag_coord.xy, quality_tier,
                );
                shadow = shadow * swtor_contact_shadow(
                    in.world_position.xyz, L, ndotl, shadow, view_z, in.frag_coord.xy, quality_tier,
                );
            }
            shadow = shadow * swtor_sun_mask;
            // Normalize Bevy directional illuminance into SWTOR diffuseLightColor (~0.5..1.5).
            var key_col: vec3<f32>;
            if room_params.w > 0.5 {
                key_col = swtor_read_diffuse_tint(ramp_tex) * max(room_params.z, 0.25);
            } else {
                key_col = clamp(swtor_linear_to_srgb((*key).color.rgb * 0.00025), vec3<f32>(0.05), vec3<f32>(2.0));
            }
            // Avoid double-counting Bevy's legacy multi-directional fill rig when
            // the room's SWTOR 2D ramp already encodes front, side, and back light.
            let eff_ambient = select(ambient_srgb, vec3<f32>(0.0), room_params.w > 0.5);
            lit_srgb = swtor_uber_directional(
                N, V, L, shadow, diffuse_srgb, gloss, key_col, eff_ambient,
                rim_scale, sky_refl_scale, spec_power_scale, max_spec_power, apply_contrast_gamma,
                ramp_tex, ramp_samp,
            );
        } else {
            lit_srgb = diffuse_srgb * max(ambient_srgb, vec3<f32>(0.25));
        }

        // Additive local point and spot lights.
        if clustered_lamps {
            lit_srgb = lit_srgb + swtor_evaluate_local_lights(
                in, N, V, diffuse_srgb, gloss, view_z,
                spec_power_scale, max_spec_power, apply_contrast_gamma, fully_fogged, ramp_tex, ramp_samp,
            );
        } else {
            lit_srgb = lit_srgb + lamps_srgb;
        }
    }

    // SWTOR two-color sky-elevation distance fog + `minReturnColor` floor.
    var fogged = vec4<f32>(lit_srgb, 0.0);
    if t6.y >= 0.5 {
        if !fog_cached {
            fog_val = swtor_eval_fog(in.world_position.xyz, t2, t3, t4, t5, t6);
        }
        fogged = vec4<f32>(mix(lit_srgb, fog_val.rgb, fog_val.w), fog_val.w);
    }
    let final_srgb = clamp(fogged.rgb + SWTOR_MIN_RETURN_COLOR, vec3<f32>(0.0), vec3<f32>(1.0));
    let emissive_atten = clamp(1.4 - fogged.w, 0.0, 1.0);
    let final_linear = swtor_srgb_to_linear(final_srgb) + in.material.emissive.rgb * emissive_atten;
    return vec4<f32>(final_linear, in.material.base_color.a);
}

struct SwtorPreparedFog {
    t2: vec4<f32>,
    t3: vec4<f32>,
    t4: vec4<f32>,
    t5: vec4<f32>,
    t6: vec4<f32>,
    fog_val: vec4<f32>,
    fog_cached: bool,
    fully_fogged: bool,
}

/// Loads the room fog parameters once and checks whether `world_pos` is
/// already 100% fogged so callers can skip local-light loops without reading
/// the fog rows a second time.
fn swtor_prepare_fog(world_pos: vec3<f32>, ramp_tex: SwtorTexture) -> SwtorPreparedFog {
    var out: SwtorPreparedFog;
    out.t2 = vec4<f32>(0.0);
    out.t3 = vec4<f32>(0.0);
    out.t4 = vec4<f32>(0.0);
    out.t5 = vec4<f32>(0.0);
    out.t6 = tex_load(ramp_tex, vec2<i32>(6, 3));
    out.fog_val = vec4<f32>(0.0);
    out.fog_cached = false;
    out.fully_fogged = false;
    if out.t6.y >= 0.5 {
        out.t2 = tex_load(ramp_tex, vec2<i32>(2, 3));
        out.t3 = tex_load(ramp_tex, vec2<i32>(3, 3));
        out.t4 = tex_load(ramp_tex, vec2<i32>(4, 3));
        out.t5 = tex_load(ramp_tex, vec2<i32>(5, 3));
        if out.t4.w >= 0.999 {
            out.fog_val = swtor_eval_fog(world_pos, out.t2, out.t3, out.t4, out.t5, out.t6);
            out.fog_cached = true;
            out.fully_fogged = out.fog_val.w >= 0.999;
        }
    }
    return out;
}

/// Evaluates SWTOR's `Grass` and `Vegetation` lighting model using Bevy's
/// clustered local lights.
fn apply_swtor_vegetation_lighting(
    in: PbrInput,
    ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
    translucency: f32,
) -> vec4<f32> {
    let N = normalize(in.N);
    let diffuse_srgb = swtor_linear_to_srgb(in.material.base_color.rgb);
    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z,
    ), in.world_position);
    let fog = swtor_prepare_fog(in.world_position.xyz, ramp_tex);
    return swtor_vegetation_lighting(
        in, ramp_tex, ramp_samp, translucency, true, vec3<f32>(0.0), fog,
        N, diffuse_srgb, view_z,
    );
}

/// [`apply_swtor_vegetation_lighting`] with the local lamps' light, in sRGB,
/// worked out by the caller from the SWTOR spatial light grid.
fn apply_swtor_vegetation_lighting_with_lamps(
    in: PbrInput,
    ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
    translucency: f32,
    local_srgb: vec3<f32>,
) -> vec4<f32> {
    let N = normalize(in.N);
    let diffuse_srgb = swtor_linear_to_srgb(in.material.base_color.rgb);
    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z,
    ), in.world_position);
    let fog = swtor_prepare_fog(in.world_position.xyz, ramp_tex);
    return swtor_vegetation_lighting(
        in, ramp_tex, ramp_samp, translucency, false, local_srgb, fog,
        N, diffuse_srgb, view_z,
    );
}

/// [`apply_swtor_vegetation_lighting_with_lamps`] reusing fog parameters and
/// surface inputs already prepared by the caller.
fn apply_swtor_vegetation_lighting_with_lamps_and_fog(
    in: PbrInput,
    ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
    translucency: f32,
    local_srgb: vec3<f32>,
    fog: SwtorPreparedFog,
    N: vec3<f32>,
    diffuse_srgb: vec3<f32>,
    view_z: f32,
) -> vec4<f32> {
    return swtor_vegetation_lighting(
        in, ramp_tex, ramp_samp, translucency, false, local_srgb, fog,
        N, diffuse_srgb, view_z,
    );
}

/// Evaluates SWTOR's `Grass` and `Vegetation` lighting model.
///
/// Unlike `Uber`, foliage and grass shaders do not apply the `1.05` ramp
/// multiplier, `light_boost`, Phong specular, stylized rim light, or hemisphere
/// sky reflection. They multiply the 2D lighting ramp directly by
/// `diffuseLightColor`, add shadow-gated directional backlit translucency when
/// looking toward the primary light, and apply the dynamic per-pixel contrast
/// curve (`1.08 - 0.13 * (ndotl * shadow + backlit_luma)`).
fn swtor_vegetation_lighting(
    in: PbrInput,
    ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
    translucency: f32,
    clustered_lamps: bool,
    lamps_srgb: vec3<f32>,
    fog: SwtorPreparedFog,
    N: vec3<f32>,
    diffuse_srgb: vec3<f32>,
    view_z: f32,
) -> vec4<f32> {
    let V = normalize(in.V);
    let p0 = tex_load(ramp_tex, vec2<i32>(0, 3));
    let room_params = vec4<f32>(p0.x * 4.0, p0.y * 4.0, p0.z * 4.0, p0.w);
    let t2 = fog.t2;
    let t3 = fog.t3;
    let t4 = fog.t4;
    let t5 = fog.t5;
    let t6 = fog.t6;
    let quality_tier = select(1u, select(0u, 2u, t6.z > 0.75), t6.z > 0.1);
    let fog_cached = fog.fog_cached;
    var fog_val = fog.fog_val;
    let fully_fogged = fog.fully_fogged;

    let ambient_srgb = swtor_linear_to_srgb(view_bindings::lights.ambient_color.rgb * 0.0012);
    let n_dir = view_bindings::lights.n_directional_lights;

    var lit_srgb = vec3<f32>(0.0);
    if !fully_fogged {
        if n_dir > 0u {
            let key_idx = swtor_primary_dir_light_index(n_dir);
            let key = &view_bindings::lights.directional_lights[key_idx];
            let global_dir = normalize((*key).direction_to_light);
            let global_casts_shadows =
                ((*key).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
            let room_light =
                swtor_resolve_world_room_light(ramp_tex, t6.w, global_dir, global_casts_shadows);
            let L = room_light.xyz;
            let ndotl = dot(N, L);
            let term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
            var shadow: f32 = 1.0;
            if term > 0.0 && swtor_sun_mask > 0.0
                    && (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                    && room_light.w > 0.5 {
                shadow = swtor_fetch_directional_shadow_tiered(
                    key_idx, in.world_position, in.world_normal, view_z, in.frag_coord.xy, quality_tier,
                );
                shadow = shadow * swtor_contact_shadow(
                    in.world_position.xyz, L, ndotl, shadow, view_z, in.frag_coord.xy, quality_tier,
                );
            }
            shadow = shadow * swtor_sun_mask;
            let shadow_term = shadow * term;
            var key_col: vec3<f32>;
            if room_params.w > 0.5 {
                key_col = swtor_read_diffuse_tint(ramp_tex) * max(room_params.z, 0.25);
            } else {
                key_col = clamp(swtor_linear_to_srgb((*key).color.rgb * 0.00025), vec3<f32>(0.05), vec3<f32>(2.0));
            }
            let eff_ambient = select(ambient_srgb, vec3<f32>(0.0), room_params.w > 0.5);

            let ramp_col = swtor_sample_ramp(ramp_tex, ramp_samp, ndotl, shadow_term);
            let back_dot = pow(clamp(dot(-V, L), 0.0, 1.0), 6.0);
            let backlit = ramp_col * (shadow_term * back_dot * translucency);
            let base_light = ramp_col * key_col + backlit;

            lit_srgb = diffuse_srgb * base_light + diffuse_srgb * eff_ambient;
            let backlit_luma = dot(vec3<f32>(0.299, 0.587, 0.114), backlit);
            let gamma = 1.08 - 0.13 * (ndotl * shadow_term + backlit_luma);
            lit_srgb = pow(max(lit_srgb, vec3<f32>(1e-5)), vec3<f32>(gamma));
        } else {
            lit_srgb = diffuse_srgb * max(ambient_srgb, vec3<f32>(0.25));
        }

        // Additive local point and spot lights (diffuse only, no specular glare on foliage).
        if clustered_lamps {
            lit_srgb = lit_srgb + swtor_evaluate_local_lights(
                in, N, V, diffuse_srgb, vec4<f32>(0.0), view_z,
                63.0, 1e6, true, fully_fogged, ramp_tex, ramp_samp,
            );
        } else {
            lit_srgb = lit_srgb + lamps_srgb;
        }
    }

    // SWTOR two-color sky-elevation distance fog + `minReturnColor` floor.
    var fogged = vec4<f32>(lit_srgb, 0.0);
    if t6.y >= 0.5 {
        if !fog_cached {
            fog_val = swtor_eval_fog(in.world_position.xyz, t2, t3, t4, t5, t6);
        }
        fogged = vec4<f32>(mix(lit_srgb, fog_val.rgb, fog_val.w), fog_val.w);
    }
    let final_srgb = clamp(fogged.rgb + SWTOR_MIN_RETURN_COLOR, vec3<f32>(0.0), vec3<f32>(1.0));
    let emissive_atten = clamp(1.4 - fogged.w, 0.0, 1.0);
    let final_linear = swtor_srgb_to_linear(final_srgb) + in.material.emissive.rgb * emissive_atten;
    return vec4<f32>(final_linear, in.material.base_color.a);
}
