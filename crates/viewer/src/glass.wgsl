// SWTOR `Glass#firstPass` shader for OpenHero.
//
// Implements Fresnel-boosted reflection, Phong specular (`gloss.a * 63 + 1`),
// hemisphere sky reflection, and SWTOR's dynamic glass alpha:
// `min(saturate(opacity * glassParams.x + saturate(spec) + dot(refl, vec3(0.3, 0.6, 0.1))), 1.0)`.

#import bevy_pbr::{
    mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
    mesh_view_bindings as view_bindings,
    mesh_view_types,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
    shadows,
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
#import viewer::swtor_lighting::{
    SWTOR_MIN_RETURN_COLOR,
    swtor_fetch_directional_shadow,
    swtor_linear_to_srgb,
    swtor_srgb_to_linear,
    swtor_extract_gloss_srgb,
    swtor_sample_ramp,
    swtor_read_room_params,
    swtor_read_diffuse_tint,
    swtor_specular_aa_max_power,
    swtor_primary_dir_light_index,
    swtor_apply_fog,
}
#import viewer::swtor_char_lighting::{
    SWTOR_SURFACE_GRANNY,
    swtor_eval_uber_local_light_one,
    swtor_light_cell,
    swtor_light_cell_index,
    swtor_listed_light,
    swtor_listed_light_near,
    swtor_set_local_specular_aa,
}
#endif
#ifdef BINDLESS
#import bevy_pbr::mesh_bindings::mesh
#endif

struct GlassMaterialUniform {
    glass_opacity_scale: f32,
    reflection_intensity: f32,
    _pad0: f32,
    _pad1: f32,
}

#ifdef BINDLESS
struct GlassMaterialIndices {
    material: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
    local_lights: u32,
    gobo_atlas: u32,
    falloff_ramp: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
var<storage> glass_indices: array<GlassMaterialIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(107)
var<storage> glass_materials: array<GlassMaterialUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> glass_material: GlassMaterialUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var ramp_sampler: sampler;
#ifndef PREPASS_PIPELINE
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var swtor_local_lights: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var swtor_gobo_atlas_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var swtor_falloff_ramp_texture: texture_2d<f32>;
#endif
#endif

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(vertex_output, is_front);
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);

#ifdef PREPASS_PIPELINE
    return deferred_output(vertex_output, pbr_input);
#else
    var out: FragmentOutput;
#ifdef BINDLESS
    let slot = mesh[vertex_output.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let bound = glass_indices[slot];
    let glass_ext = glass_materials[bound.material];
    let ramp_texture = bound.ramp_texture;
    let ramp_sampler = bound.ramp_sampler;
    let swtor_local_lights = bound.local_lights;
    let swtor_gobo_atlas_texture = bound.gobo_atlas;
    let swtor_falloff_ramp_texture = bound.falloff_ramp;
#else
    let glass_ext = glass_material;
#endif
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        out.color = pbr_input.material.base_color;
        out.color = main_pass_post_lighting_processing(pbr_input, out.color);
        return out;
    }

    let N = normalize(pbr_input.N);
    let V = normalize(pbr_input.V);
    let diffuse_srgb = swtor_linear_to_srgb(pbr_input.material.base_color.rgb);
    let gloss = swtor_extract_gloss_srgb(pbr_input, diffuse_srgb);
    let room_params = swtor_read_room_params(ramp_texture);
    let sky_refl_scale = select(0.45, room_params.y, room_params.w > 0.5);

    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z,
    ), pbr_input.world_position);

    var L = normalize(vec3<f32>(0.3, 0.8, 0.5));
    var ndotl = dot(N, L);
    var term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
    var shadow_vis: f32 = 1.0;
    var key_col = vec3<f32>(1.0);
    let n_dir = view_bindings::lights.n_directional_lights;
    if n_dir > 0u {
        let key_idx = swtor_primary_dir_light_index(n_dir);
        let key = &view_bindings::lights.directional_lights[key_idx];
        L = normalize((*key).direction_to_light);
        ndotl = dot(N, L);
        term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
        if term > 0.0
                && (pbr_input.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                && ((*key).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
            shadow_vis = swtor_fetch_directional_shadow(key_idx, pbr_input.world_position, pbr_input.world_normal, view_z, pbr_input.frag_coord.xy);
        }
        if room_params.w > 0.5 {
            key_col = swtor_read_diffuse_tint(ramp_texture) * max(room_params.z, 0.25);
        } else {
            key_col = clamp(swtor_linear_to_srgb((*key).color.rgb * 0.00025), vec3<f32>(0.05), vec3<f32>(2.0));
        }
    }

    let shadow_term = shadow_vis * term;
    let base_light = swtor_sample_ramp(ramp_texture, ramp_sampler, ndotl, shadow_term) * key_col;

    // Phong specular (`gloss.a * 63 + 1`) with Kaplanyan/Toksvig specular AA.
    let max_spec_power = swtor_specular_aa_max_power(N);
    let R = reflect(-L, N);
    let rdotv = clamp(dot(R, V), 0.0, 1.0);
    let spec_power = min(gloss.a * 63.0 + 1.0, max_spec_power);
    let spec_term = pow(rdotv, spec_power);
    let spec = base_light * gloss.rgb * spec_term;

    // Fresnel grazing reflection (`Glass#firstPass`).
    let ndotv = clamp(dot(N, V), 0.0, 1.0);
    let up_bias = clamp(N.y * 0.75 + 0.85, 0.0, 1.0);
    let f_edge = clamp(up_bias * 1.4, 0.0, 1.0);
    let fresnel = mix(f_edge, pow(up_bias, 5.0), ndotv * ndotv);
    let grazing = clamp((1.0 - ndotv) * 1.25, 0.0, 1.0);

    // Hemisphere sky reflection.
    let VR = reflect(-V, N);
    let sky_y = normalize(VR).y * 0.5 + 0.5;
    let sky_power = gloss.a * 16.0 + 3.0;
    let gloss_sat = clamp(gloss.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let gloss_att = 1.0 - dot(gloss_sat, vec3<f32>(0.4, 0.5, 0.1)) * 0.6;
    let sky_refl = base_light * gloss_att * gloss_sat * pow(abs(sky_y), sky_power) * sky_refl_scale;

    let env_refl = clamp(base_light * fresnel * grazing * glass_ext.reflection_intensity, vec3<f32>(0.0), vec3<f32>(1.5));
    let refl_total = mix(env_refl * base_light, env_refl, shadow_term);
    var lit_srgb = diffuse_srgb * base_light * 0.45 + spec + refl_total + sky_refl;

    let geom_N = normalize(pbr_input.world_normal);
    swtor_set_local_specular_aa(N);
    let cell = swtor_light_cell(swtor_local_lights, pbr_input.world_position.xyz);
    for (var ci: u32 = 0u; ci < cell.count; ci = ci + 1u) {
        let li = swtor_light_cell_index(swtor_local_lights, cell, ci);
        let near = swtor_listed_light_near(
            swtor_local_lights, li, pbr_input.world_position.xyz, SWTOR_SURFACE_GRANNY,
        );
        if !near.reaches {
            continue;
        }
        lit_srgb = lit_srgb + swtor_eval_uber_local_light_one(
            pbr_input, N, geom_N, V, diffuse_srgb, gloss, view_z,
            63.0, false, SWTOR_SURFACE_GRANNY,
            swtor_listed_light(swtor_local_lights, near), swtor_gobo_atlas_texture,
            swtor_falloff_ramp_texture, ramp_sampler,
        );
    }

    // Exact `Glass#firstPass` dynamic alpha.
    let refl_luma = clamp(dot(refl_total, vec3<f32>(0.3, 0.6, 0.1)), 0.0, 1.0);
    let alpha = clamp(
        pbr_input.material.base_color.a * glass_ext.glass_opacity_scale
            + clamp(spec_term, 0.0, 1.0)
            + refl_luma,
        0.12,
        1.0,
    );

    let fogged = swtor_apply_fog(lit_srgb, pbr_input.world_position.xyz, ramp_texture);
    let final_srgb = clamp(fogged.rgb + SWTOR_MIN_RETURN_COLOR, vec3<f32>(0.0), vec3<f32>(1.0));
    let emissive_atten = clamp(1.4 - fogged.w, 0.0, 1.0);
    out.color = vec4<f32>(swtor_srgb_to_linear(final_srgb) + pbr_input.material.emissive.rgb * emissive_atten, alpha);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
