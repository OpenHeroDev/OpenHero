// SWTOR `SkinB` character skin shader for OpenHero.
//
// Implements the exact decompiled `SkinB#firstPass` math: 3-tap RGB-split
// subsurface ramp lookup, `+0.1125 * saturate(0.35 - NdotL)` shadow lift,
// `0.625` specular scale with `gloss.a * 64 + 1`, `flushTone` and
// `fleshBrightness` velvet sheen, stylized rim, hemisphere sky reflection, and
// additive local lights.

#import viewer::swtor_tex::{tex_level, tex_sample}
#import bevy_pbr::{
    mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
    mesh_view_bindings as view_bindings,
    mesh_view_types,
    pbr_functions,
    pbr_functions::alpha_discard,
    pbr_fragment::pbr_input_from_material_slot,
    shadows,
    utils::one_at_a_time,
}

#ifdef PREPASS_PIPELINE
#import bevy_pbr::{
    prepass_io::{VertexOutput, FragmentOutput},
    pbr_deferred_functions::deferred_output,
}
#else
#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions::main_pass_post_lighting_processing,
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
}
#import viewer::swtor_char_lighting::{
    SWTOR_SURFACE_CHARACTER,
    swtor_cell_count,
    swtor_cell_light,
    swtor_light_cell,
    swtor_listed_light,
    swtor_listed_light_reaches,
    swtor_set_local_specular_aa,
    swtor_read_bloom_params,
    swtor_set_character_room,
    SWTOR_MIN_RETURN_COLOR,
    swtor_fetch_directional_shadow_ex,
    swtor_sample_cloud_shadow,
    swtor_linear_to_srgb,
    swtor_srgb_to_linear,
    swtor_extract_gloss,
    swtor_sample_ramp,
    swtor_read_room_params,
    swtor_read_diffuse_tint,
    swtor_resolve_character_light,
    swtor_eval_css_lighting,
    swtor_eval_skin_local_light_one,
    swtor_primary_dir_light_index,
    swtor_apply_character_fog,
    swtor_output_bloom_alpha,
    swtor_spec_bloom,
    swtor_player_dissolve_should_discard,
    swtor_fur_sheen,
    swtor_sample_ssao,
}
#endif

struct SkinMaterialUniform {
    flush_tone: vec4<f32>,
    flesh_brightness: f32,
    dissolve_factor: f32,
    wrinkle_intensity: f32,
    flags: u32,
    wrinkle_mult1: vec4<f32>,
    wrinkle_mult2: vec4<f32>,
    normal_strength: f32,
    palette_flags: u32,
    _pad0: u32,
    _pad1: u32,
    palette1_hsbc: vec4<f32>,
    palette2_hsbc: vec4<f32>,
    palette1_spec: vec4<f32>,
    palette2_spec: vec4<f32>,
    palette1_metal_spec: vec4<f32>,
    palette2_metal_spec: vec4<f32>,
}

#ifdef BINDLESS
// Every material of a batch shares these; a mesh's slot picks its own row of
// numbers, and a texture or sampler is its number in the shared arrays.
#import bevy_pbr::mesh_bindings::mesh
struct MaterialIndices {
    material: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
    age_map_texture: u32,
    age_map_sampler: u32,
    wrinkle_map_texture: u32,
    wrinkle_map_sampler: u32,
    wrinkle_mask_texture: u32,
    wrinkle_mask_sampler: u32,
    gloss_map_texture: u32,
    gloss_map_sampler: u32,
    palette_map_texture: u32,
    palette_map_sampler: u32,
    palette_mask_texture: u32,
    palette_mask_sampler: u32,
    unused_115: u32,
    unused_116: u32,
    unused_117: u32,
    unused_118: u32,
    unused_119: u32,
    swtor_lighting_texels: u32,
    swtor_cloud_texture: u32,
    swtor_cloud_sampler: u32,
    swtor_cloud_mask_texture: u32,
    unused_124: u32,
    swtor_local_lights: u32,
    swtor_gobo_atlas_texture: u32,
    swtor_falloff_ramp_texture: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(130)
var<storage> bound_indices: array<MaterialIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(131)
var<storage> bound_materials: array<SkinMaterialUniform>;
var<private> skin_ext: SkinMaterialUniform;
var<private> ramp_texture: u32;
var<private> ramp_sampler: u32;
var<private> age_map_texture: u32;
var<private> age_map_sampler: u32;
var<private> wrinkle_map_texture: u32;
var<private> wrinkle_map_sampler: u32;
var<private> wrinkle_mask_texture: u32;
var<private> wrinkle_mask_sampler: u32;
var<private> gloss_map_texture: u32;
var<private> gloss_map_sampler: u32;
var<private> palette_map_texture: u32;
var<private> palette_map_sampler: u32;
var<private> palette_mask_texture: u32;
var<private> palette_mask_sampler: u32;
var<private> swtor_lighting_texels: u32;
var<private> swtor_cloud_texture: u32;
var<private> swtor_cloud_sampler: u32;
var<private> swtor_cloud_mask_texture: u32;
var<private> swtor_local_lights: u32;
var<private> swtor_gobo_atlas_texture: u32;
var<private> swtor_falloff_ramp_texture: u32;

/// Picks the material of the mesh being drawn.
fn bind_material(slot: u32) {
    let bound = bound_indices[slot];
    skin_ext = bound_materials[bound.material];
    ramp_texture = bound.ramp_texture;
    ramp_sampler = bound.ramp_sampler;
    age_map_texture = bound.age_map_texture;
    age_map_sampler = bound.age_map_sampler;
    wrinkle_map_texture = bound.wrinkle_map_texture;
    wrinkle_map_sampler = bound.wrinkle_map_sampler;
    wrinkle_mask_texture = bound.wrinkle_mask_texture;
    wrinkle_mask_sampler = bound.wrinkle_mask_sampler;
    gloss_map_texture = bound.gloss_map_texture;
    gloss_map_sampler = bound.gloss_map_sampler;
    palette_map_texture = bound.palette_map_texture;
    palette_map_sampler = bound.palette_map_sampler;
    palette_mask_texture = bound.palette_mask_texture;
    palette_mask_sampler = bound.palette_mask_sampler;
    swtor_lighting_texels = bound.swtor_lighting_texels;
    swtor_cloud_texture = bound.swtor_cloud_texture;
    swtor_cloud_sampler = bound.swtor_cloud_sampler;
    swtor_cloud_mask_texture = bound.swtor_cloud_mask_texture;
    swtor_local_lights = bound.swtor_local_lights;
    swtor_gobo_atlas_texture = bound.swtor_gobo_atlas_texture;
    swtor_falloff_ramp_texture = bound.swtor_falloff_ramp_texture;
}
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> skin_ext: SkinMaterialUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var ramp_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var age_map_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var age_map_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var wrinkle_map_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
var wrinkle_map_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(107)
var wrinkle_mask_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(108)
var wrinkle_mask_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(109)
var gloss_map_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(110)
var gloss_map_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(111)
var palette_map_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(112)
var palette_map_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(113)
var palette_mask_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(114)
var palette_mask_sampler: sampler;
#ifndef PREPASS_PIPELINE
@group(#{MATERIAL_BIND_GROUP}) @binding(120)
var swtor_lighting_texels: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(121)
var swtor_cloud_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(122)
var swtor_cloud_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(123)
var swtor_cloud_mask_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(125)
var swtor_local_lights: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(126)
var swtor_gobo_atlas_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(127)
var swtor_falloff_ramp_texture: texture_2d<f32>;
#endif

/// A material with a bind group of its own has nothing to pick.
fn bind_material(slot: u32) {}
#endif

#ifndef PREPASS_PIPELINE
#ifdef USE_PALETTE
fn skin_hsl_to_rgb(h_in: f32, s: f32, l: f32) -> vec3<f32> {
    let h = fract(h_in);
    let q = select(l + s - l * s, l * (1.0 + s), l < 0.5);
    let p = 2.0 * l - q;
    let rgb_t = fract(vec3<f32>(h + 1.0 / 3.0, h, h - 1.0 / 3.0));
    var out = vec3<f32>(p);
    out = select(out, p + (q - p) * (2.0 / 3.0 - rgb_t) * 6.0, rgb_t < vec3<f32>(2.0 / 3.0));
    out = select(out, vec3<f32>(q), rgb_t < vec3<f32>(0.5));
    out = select(out, p + (q - p) * 6.0 * rgb_t, rgb_t < vec3<f32>(1.0 / 6.0));
    return select(out, vec3<f32>(l), s <= 0.0);
}

fn skin_hue_pixel(h_tex: vec4<f32>, pal: vec4<f32>) -> vec3<f32> {
    let h = fract(h_tex.g + pal.x - 0.5);
    let s = clamp(h_tex.b - pal.y + 0.5, 0.0, 1.0);
    // The game does not limit the lightness, so a bright palette can go past 1.
    let l = mix(pal.z, 1.0, pal.w * pow(max(h_tex.a, 0.0001), pal.w));
    return skin_hsl_to_rgb(h, s, l) * h_tex.r;
}

fn skin_recolour_diffuse(base_rgb: vec3<f32>, h_tex: vec4<f32>, mask: vec4<f32>) -> vec3<f32> {
    let sum = mask.r + mask.g;
    let amount = clamp(sum, 0.0, 1.0);
    if amount <= 0.0 {
        return base_rgb;
    }
    let use_p1 = mask.r >= mask.g;
    let pal = select(skin_ext.palette2_hsbc, skin_ext.palette1_hsbc, use_p1);
    let mixed = mix(base_rgb, skin_hue_pixel(h_tex, pal), amount);
    // The CPU path stores its result in bytes, which limits it in the same way.
    return clamp(mixed, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn skin_recolour_gloss(orig: vec4<f32>, mask: vec4<f32>) -> vec4<f32> {
    let sum = mask.r + mask.g;
    let amount = clamp(sum, 0.0, 1.0);
    if amount <= 0.0 {
        return orig;
    }
    let t = mask.g / (sum + 0.0001);
    let spec = mix(skin_ext.palette1_spec.rgb, skin_ext.palette2_spec.rgb, t);
    let metal_spec = mix(skin_ext.palette1_metal_spec.rgb, skin_ext.palette2_metal_spec.rgb, t);
    let s1 = clamp(mask.b * 2.0, 0.0, 1.0);
    let s2 = clamp((mask.b - 0.5) * 2.0, 0.0, 1.0);
    let final_tint = mix(mix(vec3<f32>(1.0), spec, s1), metal_spec, s2);
    let tinted = final_tint * orig.r;
    return vec4<f32>(mix(orig.rgb, tinted, amount), orig.a);
}
#endif
#endif

fn cotangent_frame(N: vec3<f32>, p: vec3<f32>, uv: vec2<f32>) -> mat3x3<f32> {
    let dp1 = dpdx(p);
    let dp2 = dpdy(p);
    let duv1 = dpdx(uv);
    let duv2 = dpdy(uv);
    let dp2perp = cross(dp2, N);
    let dp1perp = cross(N, dp1);
    let T = dp2perp * duv1.x + dp1perp * duv2.x;
    let B = dp2perp * duv1.y + dp1perp * duv2.y;
    let invmax = inverseSqrt(max(dot(T, T), dot(B, B)) + 1e-8);
    return mat3x3<f32>(T * invmax, B * invmax, N);
}

/// `SkinB`'s brightness factor from the squared ambient occlusion `ao`, for
/// a ramp tap at `u`: `(0.5 * saturate(u) + 0.5) * (0.7 - 0.7 * ao) + ao`.
/// With `ao` at 1 it is 1, so the variant without occlusion is unchanged.
fn skin_ao_brightness(u: f32, ao: f32) -> f32 {
    return (0.5 * clamp(u, 0.0, 1.0) + 0.5) * (0.7 - 0.7 * ao) + ao;
}

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var out: FragmentOutput;
#ifdef BINDLESS
    // One material at a time (see `one_at_a_time`).
    let own = mesh[vertex_output.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    loop {
        let slot = one_at_a_time(own);
        if slot == own {
            out = shade(vertex_output, is_front, slot);
            break;
        }
    }
#else
    out = shade(vertex_output, is_front, 0u);
#endif
    return out;
}

fn shade(vertex_output: VertexOutput, is_front: bool, slot: u32) -> FragmentOutput {
    bind_material(slot);
    var in = vertex_output;
    let geom_N = normalize(pbr_functions::prepare_world_normal(in.world_normal, false, is_front));

    var pbr_input = pbr_input_from_material_slot(in, is_front, slot);
    // The diffuse's own alpha weighs the rim light. The alpha test overwrites
    // it on an opaque surface.
    let rim_mask = pbr_input.material.base_color.a;
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);

#ifdef PREPASS_PIPELINE
    return deferred_output(in, pbr_input);
#else
#ifdef PLAYER_DISSOLVE
    if swtor_player_dissolve_should_discard(pbr_input.frag_coord.xy, skin_ext.dissolve_factor) {
        discard;
    }
#endif

    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        out.color = vec4<f32>(
            swtor_srgb_to_linear(pbr_input.material.base_color.rgb),
            // An unlit solid surface does not bloom.
            swtor_output_bloom_alpha(
                pbr_input.material.flags,
                pbr_input.material.base_color.a,
                0.0,
                0.0,
                swtor_lighting_texels,
                vec2<f32>(1.0, 0.0),
                1.0,
            ),
        );
        out.color = main_pass_post_lighting_processing(pbr_input, out.color);
        return out;
    }

    var N = normalize(pbr_input.N);
    if skin_ext.normal_strength != 1.0 {
        N = normalize(geom_N + (N - geom_N) * skin_ext.normal_strength);
    }
    var age_b: f32 = 1.0;
#ifdef VERTEX_UVS
    if (skin_ext.flags & 3u) != 0u {
        var delta_xy = vec2<f32>(0.0);
        if (skin_ext.flags & 1u) != 0u {
            // `ageMap` stores tangent-space XY in AG (green-down) and
            // flush/gloss attenuation in B. Flip Y to match Bevy's green-up
            // tangent space.
            let age_sample = tex_sample(age_map_texture, age_map_sampler, in.uv);
            let age_xy = age_sample.wy * 2.0 - vec2<f32>(1.0);
            delta_xy = delta_xy + vec2<f32>(age_xy.x, -age_xy.y);
            age_b = age_sample.z;
        }
#ifndef MINSPEC
        // The reduced shader draws no animated wrinkles.
        if (skin_ext.flags & 2u) != 0u {
            // 4-channel masked expression wrinkle blending (green-down -> green-up).
            let w_tex = tex_sample(wrinkle_map_texture, wrinkle_map_sampler, in.uv) * 2.0 - vec4<f32>(1.0);
            let w_mask = tex_sample(wrinkle_mask_texture, wrinkle_mask_sampler, in.uv);
            let pos_m = clamp((w_mask - vec4<f32>(0.517742)) * 2.07358, vec4<f32>(0.0), vec4<f32>(1.0));
            let neg_m = clamp((vec4<f32>(0.451613) - w_mask) * 2.21429, vec4<f32>(0.0), vec4<f32>(1.0));
            let w_sum = dot(pos_m, skin_ext.wrinkle_mult1) + dot(neg_m, skin_ext.wrinkle_mult2);
            let w_xy = w_tex.xy * clamp(w_sum, 0.0, 1.0) + w_tex.zw * clamp(-w_sum, 0.0, 1.0);
            delta_xy = delta_xy + vec2<f32>(w_xy.x, -w_xy.y) * skin_ext.wrinkle_intensity;
        }
#endif
#ifdef VERTEX_TANGENTS
        let T = normalize(in.world_tangent.xyz);
        let B = cross(geom_N, T) * in.world_tangent.w;
        N = normalize(N + T * delta_xy.x + B * delta_xy.y);
#else
        let TBN = cotangent_frame(geom_N, in.world_position.xyz, in.uv);
        N = normalize(N + TBN[0] * delta_xy.x + TBN[1] * delta_xy.y);
#endif
    }
#endif
    let V = normalize(pbr_input.V);
    // Character diffuse maps upload as `Rgba8Unorm` (or linear `Bc1/Bc3Unorm`),
    // so GPU bilinear filtering runs directly in gamma space without sRGB-to-linear round-tripping.
    var diffuse_srgb = pbr_input.material.base_color.rgb;
    var raw_gloss: vec4<f32>;
#ifdef VERTEX_UVS
    if (skin_ext.flags & 4u) != 0u {
        raw_gloss = tex_sample(gloss_map_texture, gloss_map_sampler, in.uv);
    } else {
        raw_gloss = swtor_extract_gloss(pbr_input);
    }
#ifdef USE_PALETTE
    var has_mask = false;
    var mask_sample = vec4<f32>(0.0);
    if (skin_ext.palette_flags & 3u) != 0u {
        mask_sample = tex_sample(palette_mask_texture, palette_mask_sampler, in.uv);
        has_mask = true;
    }
    if (skin_ext.palette_flags & 1u) != 0u && has_mask {
        let h_tex = tex_level(palette_map_texture, palette_map_sampler, in.uv, 1.0);
        diffuse_srgb = skin_recolour_diffuse(diffuse_srgb, h_tex, mask_sample);
    }
    if (skin_ext.palette_flags & 2u) != 0u && has_mask {
        raw_gloss = skin_recolour_gloss(raw_gloss, mask_sample);
    }
#endif
#else
    raw_gloss = swtor_extract_gloss(pbr_input);
#endif
    // `SkinB` scales gloss RGB by `0.625 * (age_b * 4.0 - 3.0)` without a 0.25 lower clamp.
    let age_gloss = age_b * 4.0 - 3.0;
    let gloss = vec4<f32>(raw_gloss.rgb * (0.625 * age_gloss), raw_gloss.a);
    // `FlushTone` in `.mat` files is already gamma-space RGB.
    let flush_srgb = clamp(skin_ext.flush_tone.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let flush_mod = mix(flush_srgb, vec3<f32>(1.0), age_b);
    let skin_diffuse = diffuse_srgb * flush_mod;
    // `SkinB` squares the screen-space ambient occlusion sample, and squares
    // it again for the rim light and the sky reflection.
    let ao_raw = swtor_sample_ssao(pbr_input.frag_coord.xy);
    let ao = ao_raw * ao_raw;
    let ao_sq = ao * ao;
    // The cutscene key and ambient are scaled by `0.25 + 0.75 * ao`.
    let css_ao = 0.25 + 0.75 * ao;

    let room_params = swtor_read_room_params(swtor_lighting_texels);
    let rim_scale = select(1.0, room_params.x, room_params.w > 0.5);
    let sky_refl_scale = select(0.35, room_params.y, room_params.w > 0.5);

    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z,
    ), pbr_input.world_position);

    let ambient_srgb = swtor_linear_to_srgb(view_bindings::lights.ambient_color.rgb * 0.0012);
    let n_dir = view_bindings::lights.n_directional_lights;

    var lit_srgb = vec3<f32>(0.0);
    var spec_bloom: f32 = 0.0;
    if n_dir > 0u {
        let key_idx = swtor_primary_dir_light_index(n_dir);
        let key = &view_bindings::lights.directional_lights[key_idx];
        let global_shadows = ((*key).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
        let resolved = swtor_resolve_character_light(swtor_lighting_texels, normalize((*key).direction_to_light), global_shadows);
        let L = resolved.xyz;
        let ndotl_raw = dot(N, L);
        let geom_ndotl_raw = dot(geom_N, L);
        // 25% half-Lambert wrap on both NdotL and geometric NdotL.
        let ndotl = mix(ndotl_raw, ndotl_raw * 0.5 + 0.5, 0.25);
        let geom_ndotl = mix(geom_ndotl_raw, geom_ndotl_raw * 0.5 + 0.5, 0.25);
        let term = clamp((ndotl + 0.25) * 6.0, 0.0, 1.0);
        var shadow_vis: f32 = 1.0;
        let disable_self = (skin_ext.flags & (1u << 16u)) != 0u;
        let shadow_id = (skin_ext.flags >> 17u) & 0x7fffu;
        if (pbr_input.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && resolved.w > 0.5
            && term > 0.0
        {
            shadow_vis = swtor_fetch_directional_shadow_ex(
                key_idx, pbr_input.world_position, pbr_input.world_normal, view_z, pbr_input.frag_coord.xy,
                swtor_lighting_texels, disable_self, shadow_id,
            );
        }
        let cloud_shadow = swtor_sample_cloud_shadow(
            swtor_lighting_texels, pbr_input.world_position.xyz,
            swtor_cloud_texture, swtor_cloud_sampler, swtor_cloud_mask_texture,
        );
        var key_col: vec3<f32>;
        if room_params.w > 0.5 {
            key_col = swtor_read_diffuse_tint(swtor_lighting_texels) * max(room_params.z, 0.25);
        } else {
            key_col = clamp(swtor_linear_to_srgb((*key).color.rgb * 0.00025), vec3<f32>(0.05), vec3<f32>(2.0));
        }
        // Ambient occlusion is not part of the shadow term. It moves the
        // ramp row and sets the brightness factor below.
        let shadow_raw = shadow_vis * term * cloud_shadow;
        // Lift shadow floor by +0.15 for softer facial shadows.
        let shadow_term = clamp(shadow_raw + 0.15, 0.0, 1.0);

        let ramp_v = shadow_term * ao;
        let lit_w = clamp(shadow_raw, 0.0, 1.0);
        let ao_gain = 1.0 + 0.05 * ao;
        let geom_s = clamp(geom_ndotl * 0.865 + 0.135, 0.0, 1.0);
#ifdef MINSPEC
        // The reduced shader takes one ramp tap, with no subsurface scatter
        // and no back-facing wrap.
        let ramp_rgb = swtor_sample_ramp(ramp_texture, ramp_sampler, ndotl, ramp_v)
            * (mix(skin_ao_brightness(ndotl, ao), 1.0, lit_w) * ao_gain)
            * (shadow_term * 0.15 * clamp(ndotl, 0.0, 1.0) + 0.925);
#else
        // 3-tap RGB-split subsurface ramp lookup across full [-1, 1] ramp U.
        let ndotl_s = clamp(ndotl * 0.9477 + 0.0523, 0.0, 1.0);
        let scatter_r = mix(ndotl_s, geom_s, 0.54);
        let scatter_gb = min(mix(ndotl_s, geom_s, 0.21), scatter_r + 0.03);
        let scatter_t = clamp(ndotl_raw + 0.85, 0.0, 1.0);
        let u_r = mix(ndotl, scatter_r, scatter_t);
        let u_gb = mix(ndotl, scatter_gb, scatter_t);
        let ramp_r = swtor_sample_ramp(ramp_texture, ramp_sampler, u_r, ramp_v).r
            * mix(skin_ao_brightness(u_r, ao), 1.0, lit_w) * ao_gain;
        let ramp_gb = swtor_sample_ramp(ramp_texture, ramp_sampler, u_gb, ramp_v).gb
            * mix(skin_ao_brightness(u_gb, ao), 1.0, lit_w) * ao_gain;
        let boost_r = shadow_term * 0.15 * clamp(u_r, 0.0, 1.0) + 0.925;
        let boost_gb = shadow_term * 0.15 * clamp(u_gb, 0.0, 1.0) + 0.925;
        var ramp_rgb = vec3<f32>(ramp_r * boost_r, ramp_gb.x * boost_gb, ramp_gb.y * boost_gb);

        // Back-facing ambient subsurface wrap ramp at v = 0.25 (shadow = 0).
        let wrap_u = mix(ndotl, ndotl_raw * 0.5 - 0.5, 0.35);
        let wrap_ramp = swtor_sample_ramp(ramp_texture, ramp_sampler, wrap_u, 0.0)
            * (skin_ao_brightness(wrap_u, ao) * ao_gain * 0.925);
        let wrap_weight = clamp(-0.25 * ndotl_raw, 0.0, 1.0);
        ramp_rgb = mix(ramp_rgb, wrap_ramp, wrap_weight);
#endif

        let shadow_lift = clamp(0.35 - ndotl, 0.0, 1.0) * 0.1125;
        let base_light = ramp_rgb * key_col;
        let css = swtor_eval_css_lighting(swtor_lighting_texels, N, true);
        let eff_light = base_light * css.base_weight + css.key_rgb * css_ao + vec3<f32>(shadow_lift);

        // Phong specular (`gloss.a * 64 + 1`) using pre-lift shadow term, modulated by SSAO.
        let spec_shadow = clamp(shadow_raw * 2.0 + 0.333, 0.0, 1.0) * ao;
        let R = reflect(-L, N);
        let rdotv = clamp(dot(R, V), 0.0, 1.0);
        let spec_term = pow(rdotv, gloss.a * 64.0 + 1.0);
        let spec = (spec_shadow * gloss.rgb) * spec_term * clamp(ndotl * 6.0, 0.0, 1.0);
        spec_bloom = swtor_spec_bloom(vec3<f32>(1.0), gloss.rgb, shadow_raw, spec_term, swtor_read_bloom_params(swtor_lighting_texels).zw);

        // Light-facing subsurface flush velvet sheen driven by `geom_s`.
        let ndotv = dot(N, V);
#ifdef MINSPEC
        let flesh_velvet = 0.0;
#else
        let flesh_velvet = clamp((geom_s - 0.27) * 3.0, 0.0, 1.0) * skin_ext.flesh_brightness;
#endif
        let surface_col = skin_diffuse + spec * flush_mod + diffuse_srgb * flush_srgb * flesh_velvet;
        let eff_ambient = select(ambient_srgb * ao, vec3<f32>(0.0), room_params.w > 0.5) + css.amb_rgb * css_ao;
        lit_srgb = clamp(surface_col * eff_light + skin_diffuse * eff_ambient, vec3<f32>(0.0), vec3<f32>(1.0));
        if (skin_ext.flags & 8u) != 0u {
            lit_srgb = clamp(lit_srgb + swtor_fur_sheen(N, V, ndotl, skin_diffuse) * eff_light, vec3<f32>(0.0), vec3<f32>(1.0));
        }

        // Stylized skin rim light (`SkinB#firstPass`: `0.2 + 0.2 * gloss_sum`, `N.y + 1.0`,
        // `diffuse_alpha`, and `ao * ao` before `rim_back`).
        let gloss_sum = clamp(dot(gloss.rgb, vec3<f32>(1.0)), 0.0, 0.35);
        let rim_up = clamp(N.y + 1.0, 0.0, 1.0);
        let rim_fresnel = clamp((clamp(1.0 - ndotv, 0.0, 1.0) - 0.35) * 1.90476, 0.0, 1.0) * rim_mask;
        let rim_back = clamp(clamp(-ndotl * 4.0, 0.0, 1.0) + 0.5, 0.0, 1.0);
        let rim_factor = clamp((0.2 + gloss_sum * 0.2) * rim_up * rim_fresnel * ao_sq, 0.0, 1.0) * rim_back;
        lit_srgb = mix(lit_srgb, eff_light * rim_scale, rim_factor);

        // Hemisphere sky reflection, modulated by `ao * ao`.
        let VR = reflect(-V, N);
        let sky_y = normalize(VR).y * 0.5 + 0.5;
        let sky_power = gloss.a * 16.0 + 3.0;
        let gloss_sat = clamp(gloss.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * ao_sq;
        let gloss_att = 1.0 - dot(gloss_sat, vec3<f32>(0.4, 0.5, 0.1)) * 0.6;
        lit_srgb = lit_srgb + base_light * gloss_att * gloss_sat * pow(abs(sky_y), sky_power) * sky_refl_scale;
    } else {
        lit_srgb = diffuse_srgb * max(ambient_srgb, vec3<f32>(0.25)) * ao;
    }

    // Additive local lights using `SkinB`'s subsurface and flush shader pass.
    // The lamps read their rim weight from the base colour's alpha, so they get
    // a copy that still holds the diffuse's own alpha.
    var lamp_input = pbr_input;
    lamp_input.material.base_color.a = rim_mask;
    swtor_set_local_specular_aa(N);
    swtor_set_character_room(swtor_lighting_texels);
    let cell = swtor_light_cell(
        swtor_local_lights, pbr_input.world_position.xyz, pbr_input.frag_coord.xy,
    );
    loop {
        let now = one_at_a_time(cell);
        if now == cell {
            let count = swtor_cell_count(swtor_local_lights, now);
            for (var ci: u32 = 0u; ci < count; ci = ci + 1u) {
                let li = swtor_cell_light(swtor_local_lights, now, ci);
                if !swtor_listed_light_reaches(
                    swtor_local_lights, li, pbr_input.world_position.xyz, SWTOR_SURFACE_CHARACTER,
                ) {
                    continue;
                }
                lit_srgb = lit_srgb + swtor_eval_skin_local_light_one(
                    lamp_input, N, geom_N, V, skin_diffuse, diffuse_srgb,
                    flush_srgb, flush_mod, skin_ext.flesh_brightness, gloss, view_z,
                    swtor_listed_light(swtor_local_lights, li), swtor_gobo_atlas_texture, swtor_falloff_ramp_texture, ramp_sampler,
                );
            }
            break;
        }
    }

    let emissive_srgb = pbr_input.material.emissive.rgb;
    let diff_max = max(diffuse_srgb.r, max(diffuse_srgb.g, diffuse_srgb.b));
    let emis_max = max(emissive_srgb.r, max(emissive_srgb.g, emissive_srgb.b));
    let emissive_mask = select(0.0, clamp(emis_max / max(diff_max, 0.001), 0.0, 1.0), emis_max > 0.0001);
    lit_srgb = lit_srgb * (1.0 - emissive_mask);

    let fogged = swtor_apply_character_fog(lit_srgb, pbr_input.world_position.xyz, swtor_lighting_texels);
    let emissive_atten = clamp(1.4 - fogged.w, 0.0, 1.0);
    let final_srgb = clamp(fogged.rgb + SWTOR_MIN_RETURN_COLOR, vec3<f32>(0.0), vec3<f32>(1.0))
        + emissive_srgb * emissive_atten;
    let out_alpha = swtor_output_bloom_alpha(
        pbr_input.material.flags,
        pbr_input.material.base_color.a,
        spec_bloom,
        emissive_mask * emissive_atten,
        swtor_lighting_texels,
        vec2<f32>(1.0, 0.0),
        1.0,
    );
    out.color = vec4<f32>(
        swtor_srgb_to_linear(final_srgb),
        out_alpha,
    );
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
