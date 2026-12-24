// SWTOR `Ice#firstPass` shader for OpenHero.
//
// Evaluates SWTOR's exact tangent-space subsurface parallax refraction
// (`(-V_ts.xy / abs(V_ts.z + 2.0)) * 25.0 * saturate(V_ts.z * 2.0) * 0.00195312`)
// sampled at mip LOD 3.0, combined with ramp lighting, Phong specular
// (`gloss.a * 63 + 1`), stylized rim light, hemisphere sky reflection, and
// additive local lights.

#import bevy_pbr::{
    mesh_view_bindings::view,
    pbr_bindings::{base_color_texture, base_color_sampler},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, calculate_view, prepare_world_normal},
    pbr_types::STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT,
}

#ifdef PREPASS_PIPELINE
#import bevy_pbr::{
    prepass_io::{VertexOutput, FragmentOutput},
    pbr_deferred_functions::deferred_output,
}
#else
#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings as view_bindings,
    pbr_functions::main_pass_post_lighting_processing,
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
}
#import viewer::swtor_lighting::{
    apply_swtor_uber_lighting_with_lamps,
    swtor_extract_gloss,
    swtor_is_fully_fogged,
    swtor_linear_to_srgb,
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

struct IceMaterialUniform {
    parallax_depth: f32,
    mip_lod: f32,
    _pad0: f32,
    _pad1: f32,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> ice_ext: IceMaterialUniform;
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

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(vertex_output, is_front);
#ifdef MAY_DISCARD
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);
#endif

#ifdef PREPASS_PIPELINE
    return deferred_output(vertex_output, pbr_input);
#else
    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        out.color = pbr_input.material.base_color;
        out.color = main_pass_post_lighting_processing(pbr_input, out.color);
        return out;
    }

#ifdef VERTEX_UVS
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
        let is_ortho = view.clip_from_view[3].w == 1.0;
        let V = calculate_view(vertex_output.world_position, is_ortho);
        let N = normalize(prepare_world_normal(vertex_output.world_normal, false, is_front));
        let TBN = cotangent_frame(N, vertex_output.world_position.xyz, vertex_output.uv);
        let V_ts = normalize(vec3<f32>(dot(V, TBN[0]), dot(V, TBN[1]), dot(V, TBN[2])));
        // Exact `Ice#firstPass` subsurface parallax formula (`mip LOD 3.0`).
        let denom = max(abs(V_ts.z + 2.0), 0.25);
        let fade = clamp(V_ts.z * 2.0, 0.0, 1.0);
        let parallax_uv = vertex_output.uv + (-V_ts.xy / denom) * ice_ext.parallax_depth * fade;
        let deep_ice = textureSampleLevel(
            base_color_texture,
            base_color_sampler,
            parallax_uv,
            ice_ext.mip_lod,
        );
        pbr_input.material.base_color = vec4<f32>(deep_ice.rgb, pbr_input.material.base_color.a);
    }
#endif

    // `Ice#firstPass` uses ramp + Phong + rim + sky reflection without the contrast gamma curve,
    // plus unified SWTOR local lights via the spatial light grid.
    let diffuse_srgb = swtor_linear_to_srgb(pbr_input.material.base_color.rgb);
    let gloss = swtor_extract_gloss(pbr_input);
    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z,
    ), pbr_input.world_position);
    let N_lit = normalize(pbr_input.N);
    let geom_N = normalize(pbr_input.world_normal);
    let V_lit = normalize(pbr_input.V);
    swtor_set_local_specular_aa(N_lit);
    var lamps = vec3<f32>(0.0);
    if !swtor_is_fully_fogged(pbr_input.world_position.xyz, ramp_texture) {
        let cell = swtor_light_cell(swtor_local_lights, pbr_input.world_position.xyz);
        for (var ci: u32 = 0u; ci < cell.count; ci = ci + 1u) {
            let li = swtor_light_cell_index(swtor_local_lights, cell, ci);
            let near = swtor_listed_light_near(
                swtor_local_lights, li, pbr_input.world_position.xyz, SWTOR_SURFACE_GRANNY,
            );
            if !near.reaches {
                continue;
            }
            lamps = lamps + swtor_eval_uber_local_light_one(
                pbr_input, N_lit, geom_N, V_lit, diffuse_srgb, gloss, view_z,
                63.0, false, SWTOR_SURFACE_GRANNY,
                swtor_listed_light(swtor_local_lights, near), swtor_gobo_atlas_texture,
                swtor_falloff_ramp_texture, ramp_sampler,
            );
        }
    }
    out.color = apply_swtor_uber_lighting_with_lamps(
        pbr_input,
        ramp_texture,
        ramp_sampler,
        63.0,
        false,
        lamps,
    );
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
