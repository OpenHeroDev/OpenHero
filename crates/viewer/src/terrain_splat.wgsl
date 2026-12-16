// SWTOR terrain painting: a tile's up to 16 layers, each one of its area's
// terrain materials, blended by the weights the tile stores per point.

#import viewer::swtor_tex::{tex_array_grad, tex_array_sample}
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
    swtor_light_count,
    swtor_listed_light,
    swtor_listed_light_reaches,
    SWTOR_SURFACE_HEIGHTMAP,
    swtor_eval_uber_local_light_one,
}
#import bevy_pbr::mesh_view_bindings as view_bindings
#endif

struct TerrainSplatUniform {
    layer: array<vec4<i32>, 4>,
    scale: array<vec4<f32>, 4>,
    weights_size: vec4<f32>,
}

#ifdef BINDLESS
// Every material of a batch shares these; a mesh's slot picks its own row of
// numbers, and a texture or sampler is its number in the shared arrays.
#import bevy_pbr::mesh_bindings::mesh
struct MaterialIndices {
    material: u32,
    layer_texture: u32,
    layer_sampler: u32,
    weight_texture: u32,
    weight_sampler: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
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
    unused_120: u32,
    unused_121: u32,
    unused_122: u32,
    unused_123: u32,
    unused_124: u32,
    swtor_local_lights: u32,
    swtor_gobo_atlas_texture: u32,
    swtor_falloff_ramp_texture: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(130)
var<storage> bound_indices: array<MaterialIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(131)
var<storage> bound_materials: array<TerrainSplatUniform>;
var<private> splat: TerrainSplatUniform;
var<private> layer_texture: u32;
var<private> layer_sampler: u32;
var<private> weight_texture: u32;
var<private> weight_sampler: u32;
var<private> ramp_texture: u32;
var<private> ramp_sampler: u32;
var<private> swtor_local_lights: u32;
var<private> swtor_gobo_atlas_texture: u32;
var<private> swtor_falloff_ramp_texture: u32;

/// Picks the material of the mesh being drawn.
fn bind_material(instance_index: u32) {
    let slot = mesh[instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let bound = bound_indices[slot];
    splat = bound_materials[bound.material];
    layer_texture = bound.layer_texture;
    layer_sampler = bound.layer_sampler;
    weight_texture = bound.weight_texture;
    weight_sampler = bound.weight_sampler;
    ramp_texture = bound.ramp_texture;
    ramp_sampler = bound.ramp_sampler;
    swtor_local_lights = bound.swtor_local_lights;
    swtor_gobo_atlas_texture = bound.swtor_gobo_atlas_texture;
    swtor_falloff_ramp_texture = bound.swtor_falloff_ramp_texture;
}
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> splat: TerrainSplatUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var layer_texture: texture_2d_array<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var layer_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var weight_texture: texture_2d_array<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var weight_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
var ramp_sampler: sampler;
#ifndef PREPASS_PIPELINE
@group(#{MATERIAL_BIND_GROUP}) @binding(125)
var swtor_local_lights: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(126)
var swtor_gobo_atlas_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(127)
var swtor_falloff_ramp_texture: texture_2d<f32>;
#endif

/// A material with a bind group of its own has nothing to pick.
fn bind_material(instance_index: u32) {}
#endif

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    bind_material(vertex_output.instance_index);
    var pbr_input = pbr_input_from_standard_material(vertex_output, is_front);
#ifdef MAY_DISCARD
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);
#endif

#ifdef PREPASS_PIPELINE
    return deferred_output(vertex_output, pbr_input);
#else
    // The mesh's UV runs 0..1 over the tile; weight point centres sit on
    // texel centres.
    let size = splat.weights_size.xy;
    let wuv = (vertex_output.uv * (size - vec2<f32>(1.0)) + vec2<f32>(0.5)) / size;
    let slots = i32(splat.weights_size.z);
    let world_xz = vertex_output.world_position.xz;
    let dpdx_xz = dpdx(world_xz);
    let dpdy_xz = dpdy(world_xz);

    var albedo = vec3<f32>(0.0);
    var total = 0.0;
    for (var g = 0; g < 4; g = g + 1) {
        if g * 4 >= slots {
            break;
        }
        let w = tex_array_sample(weight_texture, weight_sampler, wuv, g);
        let ids = splat.layer[g];
        let sc = splat.scale[g];
        for (var c = 0; c < 4; c = c + 1) {
            let layer = ids[c];
            let weight = w[c];
            if layer < 0 || weight <= 0.001 {
                continue;
            }
            let s = sc[c];
            let colour = tex_array_grad(layer_texture, layer_sampler, world_xz * s, layer, dpdx_xz * s, dpdy_xz * s).rgb;
            albedo = albedo + colour * weight;
            total = total + weight;
        }
    }
    if total > 0.001 {
        albedo = albedo / total;
    } else {
        albedo = pbr_input.material.base_color.rgb;
    }
    pbr_input.material.base_color = vec4<f32>(albedo, 1.0);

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
        let lamp_count = swtor_light_count(swtor_local_lights);
        for (var li: u32 = 0u; li < lamp_count; li = li + 1u) {
            if !swtor_listed_light_reaches(swtor_local_lights, li, pbr_input.world_position.xyz) {
                continue;
            }
            lamps = lamps + swtor_eval_uber_local_light_one(
                pbr_input, normalize(pbr_input.N), normalize(pbr_input.world_normal),
                normalize(pbr_input.V), diffuse_srgb, gloss, view_z,
                63.0, true, SWTOR_SURFACE_HEIGHTMAP,
                swtor_listed_light(swtor_local_lights, li), swtor_gobo_atlas_texture,
                swtor_falloff_ramp_texture, ramp_sampler,
            );
        }
        out.color = apply_swtor_uber_lighting_with_lamps(
            pbr_input,
            ramp_texture,
            ramp_sampler,
            63.0,
            true,
            lamps,
        );
    }
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
