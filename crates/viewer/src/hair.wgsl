// SWTOR `HairC` character hair shader for OpenHero.
//
// Implements the exact decompiled `HairC#firstPass` math: ramp lighting,
// `+0.1125 * saturate(0.35 - NdotL)` shadow lift, `directionMap` anisotropic
// highlight LUT indexed by `(saturate(NdotL), dot(N, V))` blended with Phong
// specular (`gloss.a * 64 + 1`) tinted by `normalize(albedo + 0.05)`, stylized
// rim light, hemisphere sky reflection, and additive local lights.

#import viewer::swtor_tex::{tex_level, tex_sample}
#import bevy_pbr::{
    mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
    mesh_view_bindings as view_bindings,
    mesh_view_types,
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
    swtor_eval_hair_local_light_one,
    swtor_primary_dir_light_index,
    swtor_apply_character_fog,
    swtor_output_bloom_alpha,
    swtor_spec_bloom,
    swtor_player_dissolve_should_discard,
    swtor_fur_sheen,
    swtor_sample_ssao,
    swtor_char_ao,
    swtor_char_ao_brightness,
    swtor_sample_envmap_reflection,
    swtor_blend_envmap,
}
#endif

struct HairMaterialUniform {
    rim_width: f32,
    rim_strength: f32,
    dissolve_factor: f32,
    has_direction_map: u32,
    reflection_params: vec4<f32>,
    palette_flags: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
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
    direction_map_texture: u32,
    direction_map_sampler: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
    gloss_map_texture: u32,
    gloss_map_sampler: u32,
    palette_mask_texture: u32,
    palette_mask_sampler: u32,
    palette_map_texture: u32,
    palette_map_sampler: u32,
    unused_111: u32,
    unused_112: u32,
    unused_113: u32,
    unused_114: u32,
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
var<storage> bound_materials: array<HairMaterialUniform>;
var<private> hair_ext: HairMaterialUniform;
var<private> direction_map_texture: u32;
var<private> direction_map_sampler: u32;
var<private> ramp_texture: u32;
var<private> ramp_sampler: u32;
var<private> gloss_map_texture: u32;
var<private> gloss_map_sampler: u32;
var<private> palette_mask_texture: u32;
var<private> palette_mask_sampler: u32;
var<private> palette_map_texture: u32;
var<private> palette_map_sampler: u32;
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
    hair_ext = bound_materials[bound.material];
    direction_map_texture = bound.direction_map_texture;
    direction_map_sampler = bound.direction_map_sampler;
    ramp_texture = bound.ramp_texture;
    ramp_sampler = bound.ramp_sampler;
    gloss_map_texture = bound.gloss_map_texture;
    gloss_map_sampler = bound.gloss_map_sampler;
    palette_mask_texture = bound.palette_mask_texture;
    palette_mask_sampler = bound.palette_mask_sampler;
    palette_map_texture = bound.palette_map_texture;
    palette_map_sampler = bound.palette_map_sampler;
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
var<uniform> hair_ext: HairMaterialUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var direction_map_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var direction_map_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var ramp_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var gloss_map_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
var gloss_map_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(107)
var palette_mask_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(108)
var palette_mask_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(109)
var palette_map_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(110)
var palette_map_sampler: sampler;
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
fn hair_hsl_to_rgb(h_in: f32, s: f32, l: f32) -> vec3<f32> {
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

fn hair_hue_pixel(h_tex: vec4<f32>, pal: vec4<f32>) -> vec3<f32> {
    let h = fract(h_tex.g * 0.3923 - 0.09806 + pal.x);
    let s = clamp((1.0 - pal.y) * pow(max(h_tex.b * 0.5882, 0.0001), pal.y), 0.0, 1.0);
    let l_base = mix(pal.z, 1.0, pal.w * pow(max(h_tex.a * 0.70588, 0.0001), pal.w));
    let occ = clamp(mix(h_tex.r, 1.0, h_tex.r * pal.z), 0.0, 1.0);
    // The game does not limit the lightness, so a bright palette can go past 1.
    return hair_hsl_to_rgb(h, s, l_base * occ);
}

fn hair_recolour_diffuse(base_rgb: vec3<f32>, h_tex: vec4<f32>, mask: vec4<f32>) -> vec3<f32> {
    let sum = mask.r + mask.g;
    let amount = clamp(sum, 0.0, 1.0);
    if amount <= 0.0 {
        return base_rgb;
    }
    let use_p1 = mask.r >= mask.g;
    let pal = select(hair_ext.palette2_hsbc, hair_ext.palette1_hsbc, use_p1);
    let mixed = mix(base_rgb, hair_hue_pixel(h_tex, pal), amount);
    // The CPU path stores its result in bytes, which limits it in the same way.
    return clamp(mixed, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn hair_recolour_gloss(orig: vec4<f32>, mask: vec4<f32>) -> vec4<f32> {
    let sum = mask.r + mask.g;
    let amount = clamp(sum, 0.0, 1.0);
    if amount <= 0.0 {
        return orig;
    }
    let t = mask.g / (sum + 0.0001);
    let spec = mix(hair_ext.palette1_spec.rgb, hair_ext.palette2_spec.rgb, t);
    let metal_spec = mix(hair_ext.palette1_metal_spec.rgb, hair_ext.palette2_metal_spec.rgb, t);
    let s1 = clamp(mask.b * 2.0, 0.0, 1.0);
    let s2 = clamp((mask.b - 0.5) * 2.0, 0.0, 1.0);
    let final_tint = mix(mix(vec3<f32>(1.0), spec, s1), metal_spec, s2);
    let tinted = final_tint * orig.r;
    return vec4<f32>(mix(orig.rgb, tinted, amount), orig.a);
}
#endif
#endif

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
    let in = vertex_output;
    var pbr_input = pbr_input_from_material_slot(in, is_front, slot);
    // The diffuse's own alpha weighs the environment reflection. The alpha
    // test overwrites it on an opaque surface.
    let refl_mask = pbr_input.material.base_color.a;
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);

#ifdef PREPASS_PIPELINE
    return deferred_output(in, pbr_input);
#else
#ifdef PLAYER_DISSOLVE
    if swtor_player_dissolve_should_discard(pbr_input.frag_coord.xy, hair_ext.dissolve_factor) {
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

    let N = normalize(pbr_input.N);
    let V = normalize(pbr_input.V);
    // Character diffuse maps upload as `Rgba8Unorm` (or linear `Bc1/Bc3Unorm`),
    // so GPU bilinear filtering runs directly in gamma space without sRGB-to-linear round-tripping.
    var diffuse_srgb = pbr_input.material.base_color.rgb;
    var gloss: vec4<f32>;
    var palette_mask_b: f32 = 0.0;
#ifdef VERTEX_UVS
    if (hair_ext.has_direction_map & 2u) != 0u {
        gloss = tex_sample(gloss_map_texture, gloss_map_sampler, in.uv);
    } else {
        gloss = swtor_extract_gloss(pbr_input);
    }
    var has_mask = false;
    var mask_sample = vec4<f32>(0.0);
#ifdef USE_PALETTE
    if (hair_ext.has_direction_map & 4u) != 0u || (hair_ext.palette_flags & 3u) != 0u {
        mask_sample = tex_sample(palette_mask_texture, palette_mask_sampler, in.uv);
        has_mask = true;
    }
#else
    if (hair_ext.has_direction_map & 4u) != 0u {
        mask_sample = tex_sample(palette_mask_texture, palette_mask_sampler, in.uv);
        has_mask = true;
    }
#endif
    if (hair_ext.has_direction_map & 4u) != 0u {
        palette_mask_b = mask_sample.b;
    }
#ifdef USE_PALETTE
    if (hair_ext.palette_flags & 1u) != 0u && has_mask {
        // SWTOR always reads this map at half its size, which blurs the strands
        // in a close-up. OpenHero reads the size that fits the distance.
        let h_tex = tex_sample(palette_map_texture, palette_map_sampler, in.uv);
        diffuse_srgb = hair_recolour_diffuse(diffuse_srgb, h_tex, mask_sample);
    }
    if (hair_ext.palette_flags & 2u) != 0u && has_mask {
        gloss = hair_recolour_gloss(gloss, mask_sample);
    }
#endif
#else
    gloss = swtor_extract_gloss(pbr_input);
#endif
    let hair_tint = normalize(diffuse_srgb + vec3<f32>(0.05));
    // The game's character ambient-occlusion curve. The cutscene key and
    // ambient are scaled by `0.25 + 0.75 * ao`.
    let ao = swtor_char_ao(swtor_sample_ssao(pbr_input.frag_coord.xy));
    let css_ao = 0.25 + 0.75 * ao;
    let ao_sq = ao * ao;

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
        let ndotv = dot(N, V);
        // `HairC` wrapped NdotL and +0.5 terminator offset.
        let back_t = clamp(-ndotl_raw, 0.0, 1.0) * 0.5;
        let ndotl = mix((0.5 - 0.5 * ndotl_raw) * 0.65 + ndotl_raw, ndotl_raw, back_t);
        let term = clamp((ndotl + 0.5) * 6.0, 0.0, 1.0);
        var shadow_vis: f32 = 1.0;
        let disable_self = (hair_ext.has_direction_map & (1u << 16u)) != 0u;
        let shadow_id = (hair_ext.has_direction_map >> 17u) & 0x7fffu;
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
        let shadow_term = shadow_vis * term * cloud_shadow;

        let ramp_col = swtor_sample_ramp(ramp_texture, ramp_sampler, ndotl, shadow_term * ao)
            * swtor_char_ao_brightness(ndotl, ao, shadow_term);
        let light_boost = shadow_term * 0.15 * clamp(ndotl, 0.0, 1.0) + 0.925;
        let base_light = ramp_col * light_boost * key_col;
        let shadow_lift = clamp(0.35 - ndotl, 0.0, 1.0) * 0.1125;
        let css = swtor_eval_css_lighting(swtor_lighting_texels, N, true);
        let eff_light = base_light * css.base_weight + css.key_rgb * css_ao + vec3<f32>(shadow_lift);

        // `#envmap` cubemap reflection on hair (only when `UsesReflection` is set).
        let env_mask = clamp(refl_mask, 0.0, 1.0);
        let env_sample = swtor_sample_envmap_reflection(N, V, gloss, env_mask, hair_ext.reflection_params);
        let env_diffuse = diffuse_srgb * env_sample.w;
#ifdef MINSPEC
        // The reduced shader does not tint the highlights by the hair colour.
        let spec_tint = vec3<f32>(1.0);
        let rim_tint = vec3<f32>(1.0);
#else
        let hair_tint_env = normalize(env_diffuse + vec3<f32>(0.05));
        let spec_tint = hair_tint_env;
        let rim_tint = vec3<f32>(0.75) + hair_tint_env * 0.5;
#endif

        // `HairC` anisotropic highlight from `directionMap` at `(sat(NdotL), dot(N, V))`.
        let has_dir_map = (hair_ext.has_direction_map & 1u) != 0u;
        var aniso_spec = vec3<f32>(0.0);
        if has_dir_map {
            let dir_lut = tex_level(
                direction_map_texture,
                direction_map_sampler,
                vec2<f32>(clamp(ndotl, 0.0, 1.0), clamp(ndotv, 0.0, 1.0)),
                0.0,
            ).rgb;
#ifdef MINSPEC
            aniso_spec = dir_lut * gloss.rgb;
#else
            let dir_hi = clamp((clamp(dir_lut * dir_lut - vec3<f32>(0.025), vec3<f32>(0.0), vec3<f32>(1.0))) * 2.0, vec3<f32>(0.0), vec3<f32>(1.0));
            let dir_soft = clamp((hair_tint_env + gloss.rgb) * dir_lut * 0.3333, vec3<f32>(0.0), vec3<f32>(1.0));
            aniso_spec = dir_hi * gloss.rgb + dir_soft;
#endif
        }

        // Standard Phong specular (`gloss.a * 64 + 1`) tinted by `spec_tint`, modulated by SSAO.
        let spec_shadow = clamp(shadow_term * 2.0 + 0.333, 0.0, 1.0) * ao;
        let R = reflect(-L, N);
        let rdotv = clamp(dot(R, V), 0.0, 1.0);
        let spec_term = pow(rdotv, gloss.a * 64.0 + 1.0);
        let phong_spec = (spec_shadow * gloss.rgb * spec_tint) * spec_term * clamp(ndotl * 6.0, 0.0, 1.0);
        spec_bloom = swtor_spec_bloom(vec3<f32>(1.0), gloss.rgb, shadow_term, spec_term, swtor_read_bloom_params(swtor_lighting_texels).zw);

        let aniso_weight = select(0.0, palette_mask_b, has_dir_map);
        let spec_total = mix(phong_spec, aniso_spec, aniso_weight);

        // Base diffuse + ambient clamped to [0, 1] before rim.
        let eff_ambient = select(ambient_srgb * ao, vec3<f32>(0.0), room_params.w > 0.5) + css.amb_rgb * css_ao;
        var base_col = clamp(env_diffuse * eff_light + env_diffuse * eff_ambient, vec3<f32>(0.0), vec3<f32>(1.0));
        if (hair_ext.has_direction_map & 8u) != 0u {
            base_col = clamp(base_col + swtor_fur_sheen(N, V, ndotl, env_diffuse) * eff_light, vec3<f32>(0.0), vec3<f32>(1.0));
        }

        // `HairC#firstPass` rim light: `0.2 + 0.2 * clamp(dot(gloss.rgb * gloss.a, 1), 0, 0.35)`,
        // Fresnel curve `(1 - NdotV - 0.1) / 0.775`, `N.y + 1.0`, and `ao * ao` before `rim_back`.
        let rim_color = eff_light * rim_tint * rim_scale;
        let gloss_sum = clamp(dot(gloss.rgb * gloss.a, vec3<f32>(1.0)), 0.0, 0.35);
        let rim_up = clamp(N.y + 1.0, 0.0, 1.0);
        let rim_fresnel = clamp((clamp(1.0 - ndotv, 0.0, 1.0) - 0.1) * 1.2903226, 0.0, 1.0);
        let rim_back = clamp(clamp(-ndotl * 4.0, 0.0, 1.0) + 0.5, 0.0, 1.0);
        let rim_factor = clamp((0.2 + gloss_sum * 0.2) * rim_up * rim_fresnel * ao_sq, 0.0, 1.0) * rim_back;
        base_col = mix(base_col, rim_color, rim_factor);

        lit_srgb = base_col + spec_total * eff_light
            + swtor_blend_envmap(env_sample.rgb, eff_light, shadow_term);

        // Hemisphere sky reflection (`HairC` uses `saturate(gloss^2 * 0.25)`), modulated by `ao * ao`.
        let hair_gloss_sq = clamp(gloss.rgb * gloss.rgb * 0.25, vec3<f32>(0.0), vec3<f32>(1.0)) * ao_sq;
        let VR = reflect(-V, N);
        let sky_y = normalize(VR).y * 0.5 + 0.5;
        let sky_power = gloss.a * 16.0 + 3.0;
        let gloss_att = 1.0 - dot(hair_gloss_sq, vec3<f32>(0.4, 0.5, 0.1)) * 0.6;
        lit_srgb = lit_srgb + base_light * gloss_att * hair_gloss_sq * pow(abs(sky_y), sky_power) * sky_refl_scale;
    } else {
        lit_srgb = diffuse_srgb * max(ambient_srgb, vec3<f32>(0.25)) * ao;
    }

    let geom_N = normalize(pbr_input.world_normal);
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
                lit_srgb = lit_srgb + swtor_eval_hair_local_light_one(
                    pbr_input, N, geom_N, V, diffuse_srgb, hair_tint, gloss,
                    palette_mask_b, (hair_ext.has_direction_map & 1u) != 0u,
                    direction_map_texture, direction_map_sampler, view_z,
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
