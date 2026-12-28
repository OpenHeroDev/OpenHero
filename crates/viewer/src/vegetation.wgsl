// Foliage and grass material extension shader (`Vegetation` / `Grass`).
//
// Adds backlit leaf subsurface translucency and soft overhead-sun wrap so
// outdoor canopies and grass blades glow naturally against sunlight instead
// of going pitch-black on their shaded side.

#import bevy_pbr::{
    mesh_view_bindings::view,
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
    mesh_view_bindings as view_bindings,
    pbr_functions::main_pass_post_lighting_processing,
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
}
#import viewer::swtor_lighting::{
    apply_swtor_vegetation_lighting_with_lamps_and_fog,
    swtor_linear_to_srgb,
    swtor_prepare_fog,
    swtor_set_sun_mask,
    swtor_world_sun_mask,
}
#ifndef VEGETATION_GRASS
#import viewer::swtor_char_lighting::{
    SWTOR_SURFACE_SPEED_TREE,
    swtor_eval_diffuse_local_light_one,
    swtor_light_cell,
    swtor_light_cell_index,
    swtor_listed_light,
    swtor_listed_light_near,
    swtor_set_surface_room,
}
#endif
#endif

struct VegetationMaterialUniform {
    translucency: f32,
    wrap_strength: f32,
    fade_start: f32,
    fade_end: f32,
    wind1: vec4<f32>,
    wind2: vec4<f32>,
}

#ifdef BINDLESS
// Every material of a batch shares these; a mesh's slot picks its own row of
// numbers, and a texture or sampler is its number in the shared arrays.
#import bevy_pbr::mesh_bindings::mesh
struct MaterialIndices {
    material: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
    local_lights: u32,
    gobo_atlas: u32,
    falloff_ramp: u32,
    room_lighting: u32,
    cloud: u32,
    cloud_sampler: u32,
    cloud_mask: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(130)
var<storage> bound_indices: array<MaterialIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(131)
var<storage> bound_materials: array<VegetationMaterialUniform>;
var<private> veg_ext: VegetationMaterialUniform;
var<private> ramp_texture: u32;
var<private> ramp_sampler: u32;
var<private> swtor_local_lights: u32;
var<private> swtor_gobo_atlas_texture: u32;
var<private> swtor_falloff_ramp_texture: u32;
var<private> room_lighting: u32;
var<private> cloud_texture: u32;
var<private> cloud_sampler: u32;
var<private> cloud_mask_texture: u32;

/// Picks the material of the mesh being drawn.
fn bind_material(instance_index: u32) {
    let slot = mesh[instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let bound = bound_indices[slot];
    veg_ext = bound_materials[bound.material];
    ramp_texture = bound.ramp_texture;
    ramp_sampler = bound.ramp_sampler;
    swtor_local_lights = bound.local_lights;
    swtor_gobo_atlas_texture = bound.gobo_atlas;
    swtor_falloff_ramp_texture = bound.falloff_ramp;
    room_lighting = bound.room_lighting;
    cloud_texture = bound.cloud;
    cloud_sampler = bound.cloud_sampler;
    cloud_mask_texture = bound.cloud_mask;
}
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> veg_ext: VegetationMaterialUniform;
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
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
var room_lighting: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(107)
var cloud_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(108)
var cloud_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(109)
var cloud_mask_texture: texture_2d<f32>;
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
    if veg_ext.fade_end > veg_ext.fade_start {
        let cam_dist = distance(view.world_position, vertex_output.world_position.xyz);
        let grass_fade = 1.0 - smoothstep(veg_ext.fade_start, veg_ext.fade_end, cam_dist);
        pbr_input.material.base_color.a = pbr_input.material.base_color.a * grass_fade;
    }
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);

#ifdef PREPASS_PIPELINE
    return deferred_output(vertex_output, pbr_input);
#else
    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        out.color = pbr_input.material.base_color;
        out.color = main_pass_post_lighting_processing(pbr_input, out.color);
        return out;
    }

    let diffuse_srgb = swtor_linear_to_srgb(pbr_input.material.base_color.rgb);
    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z,
    ), pbr_input.world_position);
    let N_lit = normalize(pbr_input.N);
    let fog = swtor_prepare_fog(pbr_input.world_position.xyz, ramp_texture);
    if !fog.fully_fogged {
        swtor_set_sun_mask(swtor_world_sun_mask(
            room_lighting, pbr_input.world_position.xyz,
            cloud_texture, cloud_sampler, cloud_mask_texture,
        ));
    }
    var lamps = vec3<f32>(0.0);
    // Grass chunks define VEGETATION_GRASS to compile out the local-light grid
    // and gobo/falloff loop, keeping register pressure low across dense grass
    // fields while trees and bushes still receive local lamp lighting.
#ifndef VEGETATION_GRASS
    let geom_N = normalize(pbr_input.world_normal);
    if !fog.fully_fogged {
        swtor_set_surface_room(ramp_texture);
        let cell = swtor_light_cell(swtor_local_lights, pbr_input.world_position.xyz);
        for (var ci: u32 = 0u; ci < cell.count; ci = ci + 1u) {
            let li = swtor_light_cell_index(swtor_local_lights, cell, ci);
            let near = swtor_listed_light_near(
                swtor_local_lights, li, pbr_input.world_position.xyz, SWTOR_SURFACE_SPEED_TREE,
            );
            if !near.reaches {
                continue;
            }
            lamps = lamps + swtor_eval_diffuse_local_light_one(
                pbr_input, N_lit, geom_N, diffuse_srgb, view_z,
                true, SWTOR_SURFACE_SPEED_TREE,
                swtor_listed_light(swtor_local_lights, near), swtor_gobo_atlas_texture,
                swtor_falloff_ramp_texture, ramp_sampler,
            );
        }
    }
#endif
    out.color = apply_swtor_vegetation_lighting_with_lamps_and_fog(
        pbr_input,
        ramp_texture,
        ramp_sampler,
        veg_ext.translucency,
        lamps,
        fog,
        N_lit,
        diffuse_srgb,
        view_z,
    );
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
