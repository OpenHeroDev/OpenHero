// SWTOR `Uber` world material shader for OpenHero.
//
// Replaces Bevy's GGX PBR with SWTOR's exact decompiled `Uber` lighting model:
// 2D ramp lighting, Phong specular (`gloss.a * 63 + 1`), stylized rim light,
// hemisphere sky reflection, per-pixel contrast curve (`1.08 - 0.13 * NdotL * shadow`),
// and additive local lights.

#import bevy_pbr::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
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
    apply_swtor_uber_lighting_with_lamps,
    swtor_extract_gloss,
    swtor_linear_to_srgb,
}
#import viewer::swtor_char_lighting::{
    GpuSwtorLocalLights,
    SWTOR_SURFACE_GRANNY,
    swtor_eval_uber_local_light_one,
    swtor_local_light_reaches,
}
#import bevy_pbr::mesh_view_bindings as view_bindings
#endif

struct UberMaterialUniform {
    spec_power_scale: f32,
    apply_contrast_gamma: u32,
    _pad0: u32,
    _pad1: u32,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> uber_ext: UberMaterialUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var ramp_sampler: sampler;
#ifndef PREPASS_PIPELINE
@group(#{MATERIAL_BIND_GROUP}) @binding(125)
var<storage, read> swtor_local_lights: GpuSwtorLocalLights;
@group(#{MATERIAL_BIND_GROUP}) @binding(126)
var swtor_gobo_atlas_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(127)
var swtor_falloff_ramp_texture: texture_2d<f32>;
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
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        out.color = pbr_input.material.base_color;
    } else {
        // The placed lamps, each through its own ramp, falloff and projected
        // map, as the characters take them.
        let diffuse_srgb = swtor_linear_to_srgb(pbr_input.material.base_color.rgb);
        let gloss = swtor_extract_gloss(pbr_input);
        let view_z = dot(vec4<f32>(
            view_bindings::view.view_from_world[0].z,
            view_bindings::view.view_from_world[1].z,
            view_bindings::view.view_from_world[2].z,
            view_bindings::view.view_from_world[3].z,
        ), pbr_input.world_position);
        var lamps = vec3<f32>(0.0);
        for (var li: u32 = 0u; li < swtor_local_lights.count; li = li + 1u) {
            if !swtor_local_light_reaches(swtor_local_lights.lights[li], pbr_input.world_position.xyz) {
                continue;
            }
            lamps = lamps + swtor_eval_uber_local_light_one(
                pbr_input, normalize(pbr_input.N), normalize(pbr_input.world_normal),
                normalize(pbr_input.V), diffuse_srgb, gloss, view_z,
                uber_ext.spec_power_scale, uber_ext.apply_contrast_gamma != 0u, SWTOR_SURFACE_GRANNY,
                swtor_local_lights.lights[li], swtor_gobo_atlas_texture,
                swtor_falloff_ramp_texture, ramp_sampler,
            );
        }
        out.color = apply_swtor_uber_lighting_with_lamps(
            pbr_input,
            ramp_texture,
            ramp_sampler,
            uber_ext.spec_power_scale,
            uber_ext.apply_contrast_gamma != 0u,
            lamps,
        );
    }
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
