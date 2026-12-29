// The vertex stage of SWTOR's `Vegetation` and `VegetationHighQuality`
// shaders: Bevy's own mesh vertex steps, with the game's wind sway added
// for a mesh that carries sway weights (`VEGETATION_SWAY`).
//
// The game sways each vertex in the model's own space, in game units
// (1 unit = 10 m). With p the position in game units, g the vertex's sway
// weight (its green colour byte), t the time in seconds, and the material's
// vegetationParams1 (p1) and vegetationParams2 (p2):
//
//   s = (p.x + p.y + p.z) * p1.w
//   T = t * p1.z
//   a = s + T          b = -s + 1.73 T
//   c = T - s - 0.5    d = s + 0.5 + 1.73 T
//   w = (sin a, sin c + sin d, sin b) * g * p1.y * (p2.x, p2.y, p2.x)
//   p += w * 0.001
//   normal = normalize(normal + (w.x, w.y, w.y) * 0.0065)
//
// The red colour byte says how much light shines through the leaf. The main
// pass hands it on to the fragment shader, and the other passes do not need it.
//
// Also runs on prepass and shadow passes (`PREPASS_PIPELINE`), so a swaying
// tree casts a matching shadow. The main pass draws only the pixels whose depth
// equals the depth the prepass wrote. Both passes therefore have to work out
// the clip position with the same steps, and it is marked `@invariant` in both.

#ifdef PREPASS_PIPELINE
#import bevy_pbr::{
    mesh_functions,
    skinning,
    view_transformations::position_world_to_clip,
}
struct PrepassGlobals {
    time: f32,
    delta_time: f32,
    frame_count: u32,
#ifdef SIXTEEN_BYTE_ALIGNMENT
    _webgl2_padding: f32,
#endif
}
@group(0) @binding(1) var<uniform> globals: PrepassGlobals;
#else
#import bevy_pbr::{
    mesh_functions,
    skinning,
    mesh_view_bindings::globals,
    view_transformations::position_world_to_clip,
}
#endif

// What Bevy's `prepass_io` and `forward_io` hand to the fragment shader, at the
// same locations. They are written out here because Bevy's own structs do not
// mark the position `@invariant`.
#ifdef PREPASS_PIPELINE
struct FoliageOutput {
    @builtin(position) @invariant position: vec4<f32>,
#ifdef VERTEX_UVS_A
    @location(0) uv: vec2<f32>,
#endif
#ifdef VERTEX_UVS_B
    @location(1) uv_b: vec2<f32>,
#endif
#ifdef NORMAL_PREPASS_OR_DEFERRED_PREPASS
    @location(2) world_normal: vec3<f32>,
#ifdef VERTEX_TANGENTS
    @location(3) world_tangent: vec4<f32>,
#endif
#endif
    @location(4) world_position: vec4<f32>,
#ifdef MOTION_VECTOR_PREPASS
    @location(5) previous_world_position: vec4<f32>,
#endif
#ifdef UNCLIPPED_DEPTH_ORTHO_EMULATION
    @location(6) unclipped_depth: f32,
#endif
#ifdef VERTEX_OUTPUT_INSTANCE_INDEX
    @location(7) @interpolate(flat) instance_index: u32,
#endif
#ifdef VERTEX_COLORS
    @location(8) color: vec4<f32>,
#endif
#ifdef VISIBILITY_RANGE_DITHER
    @location(9) @interpolate(flat) visibility_range_dither: i32,
#endif
}
#else
struct FoliageOutput {
    @builtin(position) @invariant position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
#ifdef VERTEX_UVS_A
    @location(2) uv: vec2<f32>,
#endif
#ifdef VERTEX_UVS_B
    @location(3) uv_b: vec2<f32>,
#endif
#ifdef VERTEX_TANGENTS
    @location(4) world_tangent: vec4<f32>,
#endif
#ifdef VERTEX_COLORS
    @location(5) color: vec4<f32>,
#endif
#ifdef VERTEX_OUTPUT_INSTANCE_INDEX
    @location(6) @interpolate(flat) instance_index: u32,
#endif
#ifdef VISIBILITY_RANGE_DITHER
    @location(7) @interpolate(flat) visibility_range_dither: i32,
#endif
#ifdef VEGETATION_SWAY
    // The red colour byte. `vegetation.wgsl` takes it beside Bevy's struct.
    @location(8) red: f32,
#endif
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
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> veg_ext: VegetationMaterialUniform;
#endif

struct Vertex {
    @builtin(instance_index) instance_index: u32,
#ifdef VERTEX_POSITIONS
    @location(0) position: vec3<f32>,
#endif
#ifdef VERTEX_NORMALS
    @location(1) normal: vec3<f32>,
#endif
#ifdef VERTEX_UVS_A
    @location(2) uv: vec2<f32>,
#endif
#ifdef VERTEX_UVS_B
    @location(3) uv_b: vec2<f32>,
#endif
#ifdef VERTEX_TANGENTS
    @location(4) tangent: vec4<f32>,
#endif
#ifdef VERTEX_COLORS
    @location(5) color: vec4<f32>,
#endif
#ifdef SKINNED
    @location(6) joint_indices: vec4<u32>,
    @location(7) joint_weights: vec4<f32>,
#endif
#ifdef VEGETATION_SWAY
    // The green colour byte (the sway) and the red one (the light that shines
    // through), each from 0 to 1.
    @location(8) sway: vec2<f32>,
#endif
};

// The sway, in metres, of a vertex at `position` (metres, model space)
// `time` seconds into the run.
fn wind_offset(position: vec3<f32>, weight: f32, instance_index: u32, time: f32) -> vec3<f32> {
#ifdef BINDLESS
    let slot = mesh[instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let veg_ext = bound_materials[bound_indices[slot].material];
#endif
    let p1 = veg_ext.wind1;
    let p2 = veg_ext.wind2;
    let game = position * 0.1;
    let s = (game.x + game.y + game.z) * p1.w;
    let t = time * p1.z;
    let a = s + t;
    let b = -s + 1.73 * t;
    let c = t - s - 0.5;
    let d = s + 0.5 + 1.73 * t;
    return vec3<f32>(sin(a), sin(c) + sin(d), sin(b)) * (weight * p1.y) * vec3<f32>(p2.x, p2.y, p2.x);
}

@vertex
fn vertex(vertex_in: Vertex) -> FoliageOutput {
    var out: FoliageOutput;
    var vertex = vertex_in;

#ifdef VEGETATION_SWAY
#ifdef VERTEX_POSITIONS
    let w = wind_offset(vertex.position, vertex.sway.x, vertex_in.instance_index, globals.time);
    // 0.001 game units, in metres.
    vertex.position = vertex.position + w * 0.01;
#ifdef VERTEX_NORMALS
    vertex.normal = normalize(vertex.normal + vec3<f32>(w.x, w.y, w.y) * 0.0065);
#endif
#endif
#endif

    let mesh_world_from_local = mesh_functions::get_world_from_local(vertex_in.instance_index);
#ifdef SKINNED
    var world_from_local = skinning::skin_model(
        vertex.joint_indices,
        vertex.joint_weights,
        vertex_in.instance_index
    );
#else
    var world_from_local = mesh_world_from_local;
#endif

#ifdef PREPASS_PIPELINE
#ifdef NORMAL_PREPASS_OR_DEFERRED_PREPASS
#ifdef VERTEX_NORMALS
#ifdef SKINNED
    out.world_normal = skinning::skin_normals(world_from_local, vertex.normal);
#else
    out.world_normal = mesh_functions::mesh_normal_local_to_world(
        vertex.normal,
        vertex_in.instance_index
    );
#endif
#endif
#ifdef VERTEX_TANGENTS
    out.world_tangent = mesh_functions::mesh_tangent_local_to_world(
        world_from_local,
        vertex.tangent,
        vertex_in.instance_index
    );
#endif
#endif
#else
#ifdef VERTEX_NORMALS
#ifdef SKINNED
    out.world_normal = skinning::skin_normals(world_from_local, vertex.normal);
#else
    out.world_normal = mesh_functions::mesh_normal_local_to_world(
        vertex.normal,
        vertex_in.instance_index
    );
#endif
#endif
#ifdef VERTEX_TANGENTS
    out.world_tangent = mesh_functions::mesh_tangent_local_to_world(
        world_from_local,
        vertex.tangent,
        vertex_in.instance_index
    );
#endif
#endif

#ifdef VERTEX_POSITIONS
    out.world_position = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0));
    out.position = position_world_to_clip(out.world_position.xyz);
#ifdef PREPASS_PIPELINE
#ifdef UNCLIPPED_DEPTH_ORTHO_EMULATION
    out.unclipped_depth = out.position.z;
    out.position.z = min(out.position.z, 1.0);
#endif
#ifdef MOTION_VECTOR_PREPASS
    // Where the wind held the vertex in the last frame.
    var previous_position = vertex_in.position;
#ifdef VEGETATION_SWAY
    previous_position = previous_position + 0.01 * wind_offset(
        vertex_in.position, vertex.sway.x, vertex_in.instance_index,
        globals.time - globals.delta_time,
    );
#endif
    out.previous_world_position = mesh_functions::mesh_position_local_to_world(
        world_from_local, vec4<f32>(previous_position, 1.0));
#endif
#endif
#endif

#ifdef VERTEX_UVS_A
    out.uv = vertex.uv;
#endif
#ifdef VERTEX_UVS_B
    out.uv_b = vertex.uv_b;
#endif

#ifdef VERTEX_COLORS
    out.color = vertex.color;
#endif

#ifndef PREPASS_PIPELINE
#ifdef VEGETATION_SWAY
    out.red = vertex.sway.y;
#endif
#endif

#ifdef VERTEX_OUTPUT_INSTANCE_INDEX
    out.instance_index = vertex_in.instance_index;
#endif

#ifdef VISIBILITY_RANGE_DITHER
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        vertex_in.instance_index, mesh_world_from_local[3]);
#endif

    return out;
}
