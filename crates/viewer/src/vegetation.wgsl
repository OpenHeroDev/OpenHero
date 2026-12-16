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
    pbr_functions::main_pass_post_lighting_processing,
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
}
#import viewer::swtor_lighting::apply_swtor_vegetation_lighting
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
}
@group(#{MATERIAL_BIND_GROUP}) @binding(130)
var<storage> bound_indices: array<MaterialIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(131)
var<storage> bound_materials: array<VegetationMaterialUniform>;
var<private> veg_ext: VegetationMaterialUniform;
var<private> ramp_texture: u32;
var<private> ramp_sampler: u32;

/// Picks the material of the mesh being drawn.
fn bind_material(instance_index: u32) {
    let slot = mesh[instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let bound = bound_indices[slot];
    veg_ext = bound_materials[bound.material];
    ramp_texture = bound.ramp_texture;
    ramp_sampler = bound.ramp_sampler;
}
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> veg_ext: VegetationMaterialUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var ramp_sampler: sampler;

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

    out.color = apply_swtor_vegetation_lighting(
        pbr_input,
        ramp_texture,
        ramp_sampler,
        veg_ext.translucency,
    );
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
