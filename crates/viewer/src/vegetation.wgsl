// The fragment stage of trees and bushes, for the game's `Vegetation` and
// `VegetationHighQuality` shaders. The light itself is worked out in
// `swtor_foliage_lighting.wgsl`.
//
// The game works the backlight out for each vertex. Here the vertex stage
// only hands over the red colour byte that weighs it, and the rest is worked
// out for each pixel. A model without colour bytes (no `VEGETATION_SWAY`) has
// no such value and lets no light through.
//
// `VEGETATION_DEPTH_DRAWN` says that the depth prepass has already drawn this
// mesh with the same alpha test, and that the depth test lets only the nearest
// leaf through. The shader then has nothing left to discard.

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
    mesh_view_bindings as view_bindings,
    pbr_functions::main_pass_post_lighting_processing,
    pbr_types::{PbrInput, STANDARD_MATERIAL_FLAGS_UNLIT_BIT},
}
#import viewer::swtor_lighting::{
    swtor_linear_to_srgb,
    swtor_prepare_fog,
    swtor_set_bloom_numbers,
    swtor_set_sun_mask,
    swtor_world_alpha,
    swtor_world_sun_mask,
}
#import viewer::swtor_foliage_lighting::{SwtorLeaf, swtor_vegetation_lighting}
#import viewer::swtor_tex::tex_sample
#import bevy_pbr::utils::one_at_a_time
#import viewer::swtor_char_lighting::{
    SWTOR_SURFACE_SPEED_TREE,
    swtor_eval_diffuse_local_light_one,
    swtor_cell_count,
    swtor_cell_light,
    swtor_light_cell,
    swtor_listed_light,
    swtor_listed_light_reaches,
    swtor_set_surface_room,
}
#endif

struct VegetationMaterialUniform {
    // 1 for a `VegetationHighQuality` material, and 0 for `Vegetation`.
    high_quality: u32,
    // 1 where the gloss map is bound.
    has_gloss: u32,
    // `vegetationParams1` and `vegetationParams2`.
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
    gloss_map: u32,
    gloss_sampler: u32,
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
var<private> gloss_map: u32;
var<private> gloss_sampler: u32;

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
    gloss_map = bound.gloss_map;
    gloss_sampler = bound.gloss_sampler;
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
@group(#{MATERIAL_BIND_GROUP}) @binding(110)
var gloss_map: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(111)
var gloss_sampler: sampler;
#endif

/// A material with a bind group of its own has nothing to pick.
fn bind_material(instance_index: u32) {}
#endif

#ifndef PREPASS_PIPELINE
/// What the lighting reads of the leaf at this pixel.
fn leaf_surface(vertex_output: VertexOutput, pbr_input: PbrInput, red: f32) -> SwtorLeaf {
    var leaf: SwtorLeaf;
    leaf.high_quality = veg_ext.high_quality != 0u;
    leaf.vertex_normal = vertex_output.world_normal;
    leaf.normal = normalize(vertex_output.world_normal);
    leaf.highlight_view = normalize(pbr_input.V);
    leaf.gloss = vec4<f32>(0.0);
    leaf.red = red;
    leaf.first_params = veg_ext.wind1;
    leaf.second_params = veg_ext.wind2;
    if leaf.high_quality {
        // Bevy turns the normal around on the back of a two-sided leaf, and
        // the game does not. A normal map never points away from the model's
        // own normal, so a normal that does has been turned around.
        let mapped = normalize(pbr_input.N);
        leaf.normal = select(mapped, -mapped, dot(mapped, vertex_output.world_normal) < 0.0);
#ifdef VERTEX_TANGENTS
        // The game means to turn the way to the camera into the space of the
        // normal map here, but it multiplies by the matrix the other way
        // around. It then compares the result with a reflection in world
        // space. The highlight therefore lies elsewhere than a correct one
        // would, and this repeats what the game shows. The game's bitangent
        // points down the texture and Bevy's points up, hence the minus sign.
        let eye = view_bindings::view.world_position - pbr_input.world_position.xyz;
        let tangent = vertex_output.world_tangent;
        let bitangent = -tangent.w * cross(vertex_output.world_normal, tangent.xyz);
        let turned = eye.x * tangent.xyz + eye.y * bitangent + eye.z * vertex_output.world_normal;
        leaf.highlight_view = turned * inverseSqrt(max(dot(turned, turned), 1e-8));
#endif
    }
#ifdef VERTEX_UVS_A
    if veg_ext.has_gloss != 0u {
        let uv = (pbr_input.material.uv_transform * vec3<f32>(vertex_output.uv, 1.0)).xy;
        leaf.gloss = tex_sample(gloss_map, gloss_sampler, uv);
    }
#endif
    return leaf;
}
#endif

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
#ifndef PREPASS_PIPELINE
#ifdef VEGETATION_SWAY
    // The red colour byte, which `vegetation_vertex.wgsl` adds to its output.
    @location(8) vertex_red: f32,
#endif
#endif
) -> FragmentOutput {
    bind_material(vertex_output.instance_index);
    var pbr_input = pbr_input_from_standard_material(vertex_output, is_front);
#ifdef VEGETATION_DEPTH_DRAWN
    pbr_input.material.base_color.a = 1.0;
#else
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);
#endif

#ifdef PREPASS_PIPELINE
    return deferred_output(vertex_output, pbr_input);
#else
    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        // An unlit solid surface does not bloom.
        out.color = vec4<f32>(
            pbr_input.material.base_color.rgb,
            swtor_world_alpha(pbr_input.material.flags, pbr_input.material.base_color.a, 0.0),
        );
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
#ifdef VEGETATION_SWAY
    let red = vertex_red;
#else
    let red = 0.0;
#endif
    let leaf = leaf_surface(vertex_output, pbr_input, red);
    let fog = swtor_prepare_fog(pbr_input.world_position.xyz, ramp_texture);
    if !fog.fully_fogged {
        swtor_set_sun_mask(swtor_world_sun_mask(
            room_lighting, pbr_input.world_position.xyz,
            cloud_texture, cloud_sampler, cloud_mask_texture,
        ));
    }
    var lamps = vec3<f32>(0.0);
    let geom_N = normalize(vertex_output.world_normal);
    if !fog.fully_fogged {
        swtor_set_surface_room(ramp_texture);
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
                        swtor_local_lights, li, pbr_input.world_position.xyz, SWTOR_SURFACE_SPEED_TREE,
                    ) {
                        continue;
                    }
                    lamps = lamps + swtor_eval_diffuse_local_light_one(
                        pbr_input, leaf.normal, geom_N, diffuse_srgb, view_z,
                        true, SWTOR_SURFACE_SPEED_TREE,
                        swtor_listed_light(swtor_local_lights, li), swtor_gobo_atlas_texture,
                        swtor_falloff_ramp_texture, ramp_sampler,
                    );
                }
                break;
            }
        }
    }
    swtor_set_bloom_numbers(room_lighting);
    out.color = swtor_vegetation_lighting(
        pbr_input, ramp_texture, ramp_sampler, leaf, lamps, fog, diffuse_srgb, view_z,
    );
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
