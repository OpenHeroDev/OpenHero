// `UberHueable` shader: two-channel `hue1`/`hue2` tinting via `paletteMaskMap.rg`,
// `paletteMaskMap.b` attenuation, `Uber` ramp/specular/rim/sky reflection,
// `#usesFur`, and `*_fade` player dissolve.

#import viewer::swtor_tex::{tex_sample}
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
#import viewer::swtor_lighting::swtor_world_reflection
#import viewer::swtor_char_lighting::{
    swtor_cell_count,
    swtor_cell_light,
    swtor_light_cell,
    swtor_listed_light,
    swtor_listed_light_reaches,
    swtor_set_local_specular_aa,
    swtor_read_bloom_params,
    swtor_set_character_room,
    SWTOR_MIN_RETURN_COLOR,
    SWTOR_SURFACE_CHARACTER,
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
    swtor_eval_uber_local_light_one,
    swtor_primary_dir_light_index,
    swtor_apply_fog,
    swtor_output_bloom_alpha,
    swtor_spec_bloom,
    swtor_player_dissolve_should_discard,
    swtor_fur_sheen,
    swtor_sample_ssao,
    swtor_uber_ao,
    swtor_char_ao_brightness,
}
#endif

struct UberHueableUniform {
    hue1: vec4<f32>,
    hue2: vec4<f32>,
    flags: u32,
    dissolve_factor: f32,
    _pad0: f32,
    _pad1: f32,
    // The environment reflection's intensity, blur, contrast and gloss tint.
    reflection: vec4<f32>,
}

#ifdef BINDLESS
// Every material of a batch shares these; a mesh's slot picks its own row of
// numbers, and a texture or sampler is its number in the shared arrays.
#import bevy_pbr::mesh_bindings::mesh
struct MaterialIndices {
    material: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
    gloss_map_texture: u32,
    gloss_map_sampler: u32,
    palette_mask_texture: u32,
    palette_mask_sampler: u32,
    unused_107: u32,
    unused_108: u32,
    unused_109: u32,
    unused_110: u32,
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
var<storage> bound_materials: array<UberHueableUniform>;
var<private> uh_ext: UberHueableUniform;
var<private> ramp_texture: u32;
var<private> ramp_sampler: u32;
var<private> gloss_map_texture: u32;
var<private> gloss_map_sampler: u32;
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
    uh_ext = bound_materials[bound.material];
    ramp_texture = bound.ramp_texture;
    ramp_sampler = bound.ramp_sampler;
    gloss_map_texture = bound.gloss_map_texture;
    gloss_map_sampler = bound.gloss_map_sampler;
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
var<uniform> uh_ext: UberHueableUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var ramp_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var gloss_map_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var gloss_map_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var palette_mask_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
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
    if swtor_player_dissolve_should_discard(pbr_input.frag_coord.xy, uh_ext.dissolve_factor) {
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
    var diffuse_srgb = pbr_input.material.base_color.rgb;
    var gloss: vec4<f32>;
    var mask_ao: f32 = 1.0;

#ifdef VERTEX_UVS
    if (uh_ext.flags & 1u) != 0u {
        gloss = tex_sample(gloss_map_texture, gloss_map_sampler, in.uv);
    } else {
        gloss = swtor_extract_gloss(pbr_input);
    }
    if (uh_ext.flags & 2u) != 0u {
        let mask = tex_sample(palette_mask_texture, palette_mask_sampler, in.uv);
        let hue_mix = mask.r * uh_ext.hue1 + mask.g * uh_ext.hue2;
        diffuse_srgb = mix(diffuse_srgb, hue_mix.rgb, clamp(hue_mix.a, 0.0, 1.0));
        mask_ao = select(mask.b, 1.0, mask.b <= 0.001);
    }
#else
    gloss = swtor_extract_gloss(pbr_input);
#endif

    let uses_fur = (uh_ext.flags & 4u) != 0u;
    if uses_fur {
        gloss.a = gloss.a * 0.5;
    }
#ifdef SWTOR_WORLD_ENVMAP
    let reflected = swtor_world_reflection(
        N, V, reflect(-V, N), gloss, refl_mask, uh_ext.reflection,
    );
    diffuse_srgb = diffuse_srgb * reflected.w;
#endif

    let room_params = swtor_read_room_params(swtor_lighting_texels);
    let rim_scale = select(1.0, room_params.x, room_params.w > 0.5);
    let sky_refl_scale = select(0.35, room_params.y, room_params.w > 0.5);
    // The game's world ambient-occlusion curve. The cutscene key and
    // ambient are scaled by `0.25 + 0.75 * ao`.
    // The lamps take the raw occlusion.
    let ssao = swtor_sample_ssao(pbr_input.frag_coord.xy);
    let ao = swtor_uber_ao(ssao);
    let css_ao = 0.25 + 0.75 * ao;
    let ao_sq = ao * ao;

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
        let ndotl = dot(N, L);
        let term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
        var shadow_vis: f32 = 1.0;
        let disable_self = (uh_ext.flags & (1u << 16u)) != 0u;
        let shadow_id = (uh_ext.flags >> 17u) & 0x7fffu;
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
            * swtor_char_ao_brightness(ndotl, ao, shadow_term - 0.15);
        let light_boost = shadow_term * 0.15 * clamp(ndotl, 0.0, 1.0) + 0.925;
        let base_light = ramp_col * light_boost * key_col;

        let css = swtor_eval_css_lighting(swtor_lighting_texels, N, false);
        let eff_light = base_light * css.base_weight + css.key_rgb * css_ao;
        let eff_ambient = select(ambient_srgb * ao, vec3<f32>(0.0), room_params.w > 0.5) + css.amb_rgb * css_ao;

        let R = reflect(-L, N);
        let rdotv = clamp(dot(R, V), 0.0, 1.0);
        let spec_term = pow(rdotv, gloss.a * 63.0 + 1.0);
        let spec = (eff_light * gloss.rgb * ao) * spec_term;
        spec_bloom = swtor_spec_bloom(eff_light, gloss.rgb, shadow_term, spec_term, swtor_read_bloom_params(swtor_lighting_texels).zw);

        lit_srgb = diffuse_srgb * eff_light + spec;

        if uses_fur {
            lit_srgb = lit_srgb + swtor_fur_sheen(N, V, ndotl, diffuse_srgb) * eff_light;
        }

        // `UberHueable` rim formula (`(0.5 - |N·V|) * 2.5 * (1.1 - N.y^2)`), modulated by `ao * ao`.
        let ndotv = abs(dot(N, V));
        let rim_gloss = clamp(dot(gloss.rgb, vec3<f32>(0.5)), 0.0, 1.0) * 0.6 + 0.15;
        let rim_up = clamp(1.1 - N.y * N.y, 0.0, 1.0);
        let rim_factor = clamp((0.5 - ndotv) * 2.5, 0.0, 1.0) * rim_gloss * rim_up * ao_sq;
        lit_srgb = mix(lit_srgb, eff_light * rim_scale, rim_factor);

        // Hemisphere sky reflection, modulated by `ao * ao`.
        let gloss_sat = clamp(gloss.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * ao_sq;
        let VR = reflect(-V, N);
        let sky_y = normalize(VR).y * 0.5 + 0.5;
        let sky_power = gloss.a * 16.0 + 3.0;
        let gloss_att = 1.0 - dot(gloss_sat, vec3<f32>(0.4, 0.5, 0.1)) * 0.6;
        lit_srgb = lit_srgb + base_light * gloss_att * gloss_sat * pow(abs(sky_y), sky_power) * sky_refl_scale;
        lit_srgb = lit_srgb + diffuse_srgb * eff_ambient;
#ifdef SWTOR_WORLD_ENVMAP
        lit_srgb = lit_srgb + reflected.rgb * mix(base_light, vec3<f32>(1.0), shadow_term);
#endif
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
                lit_srgb = lit_srgb + swtor_eval_uber_local_light_one(
                    pbr_input, N, geom_N, V, diffuse_srgb, gloss, view_z,
                    63.0, false, SWTOR_SURFACE_CHARACTER, ssao,
                    swtor_listed_light(swtor_local_lights, li), swtor_gobo_atlas_texture, swtor_falloff_ramp_texture, ramp_sampler,
                );
            }
            break;
        }
    }

    lit_srgb = lit_srgb * mask_ao;

    let emissive_srgb = pbr_input.material.emissive.rgb;
    let diff_max = max(diffuse_srgb.r, max(diffuse_srgb.g, diffuse_srgb.b));
    let emis_max = max(emissive_srgb.r, max(emissive_srgb.g, emissive_srgb.b));
    let emissive_mask = select(0.0, clamp(emis_max / max(diff_max, 0.001), 0.0, 1.0), emis_max > 0.0001);
    lit_srgb = lit_srgb * (1.0 - emissive_mask);

    let fogged = swtor_apply_fog(lit_srgb, pbr_input.world_position.xyz, swtor_lighting_texels);
    let emissive_atten = clamp(1.4 - fogged.w, 0.0, 1.0);
    let final_srgb = clamp(fogged.rgb + SWTOR_MIN_RETURN_COLOR, vec3<f32>(0.0), vec3<f32>(1.0))
        + emissive_srgb * emissive_atten;
    let out_alpha = swtor_output_bloom_alpha(
        pbr_input.material.flags,
        pbr_input.material.base_color.a,
        spec_bloom,
        emissive_mask,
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
