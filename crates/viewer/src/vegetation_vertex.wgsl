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
// A grass card (`VEGETATION_FOOT`) is oriented around its foot in XZ to face
// `view.world_position` without tilting on X or Z, and a card that stands
// wholly past its fade distance, where the fragment shader would discard all
// of it, is clipped here.
//
// Also runs on prepass and shadow passes (`PREPASS_PIPELINE`) so swaying
// trees and grass cast matching shadows.

#ifdef PREPASS_PIPELINE
#import bevy_pbr::{
    mesh_functions,
    skinning,
    prepass_io::VertexOutput,
    mesh_view_bindings::view,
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
    forward_io::VertexOutput,
    mesh_view_bindings::{globals, view},
    view_transformations::position_world_to_clip,
}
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
    @location(8) sway: f32,
#endif
#ifdef VEGETATION_FOOT
    @location(9) foot: vec2<f32>,
#endif
};

#ifdef VEGETATION_FOOT
// Whether the card on `foot` (world x and z) is all past the fade's end. Every
// corner of a card is as far from the foot across the ground, so they agree
// and the card goes whole. Height only adds to the distance the fragment
// shader fades by; the slack covers the sway and rounding.
fn card_has_faded(position: vec3<f32>, foot: vec2<f32>, instance_index: u32) -> bool {
#ifdef BINDLESS
    let slot = mesh[instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let veg_ext = bound_materials[bound_indices[slot].material];
#endif
    return veg_ext.fade_end > veg_ext.fade_start
        && distance(view.world_position.xz, foot)
            > veg_ext.fade_end + distance(position.xz, foot) + 0.25;
}
#endif

// The sway, in metres, of a vertex at `position` (metres, model space).
fn wind_offset(position: vec3<f32>, weight: f32, instance_index: u32) -> vec3<f32> {
#ifdef BINDLESS
    let slot = mesh[instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let veg_ext = bound_materials[bound_indices[slot].material];
#endif
    let p1 = veg_ext.wind1;
    let p2 = veg_ext.wind2;
    let game = position * 0.1;
    let s = (game.x + game.y + game.z) * p1.w;
    let t = globals.time * p1.z;
    let a = s + t;
    let b = -s + 1.73 * t;
    let c = t - s - 0.5;
    let d = s + 0.5 + 1.73 * t;
    return vec3<f32>(sin(a), sin(c) + sin(d), sin(b)) * (weight * p1.y) * vec3<f32>(p2.x, p2.y, p2.x);
}

@vertex
fn vertex(vertex_in: Vertex) -> VertexOutput {
    var out: VertexOutput;
    var vertex = vertex_in;

#ifdef VEGETATION_FOOT
#ifdef VERTEX_POSITIONS
    // Rotate the grass quad around its foot in XZ only so it faces the camera
    // without tilting off terrain slopes.
    let to_cam_xz = view.world_position.xz - vertex_in.foot;
    let len_sq = dot(to_cam_xz, to_cam_xz);
    let forward_xz = select(vec2<f32>(0.0, 1.0), to_cam_xz * inverseSqrt(len_sq), len_sq > 1e-6);
    let right_xz = vec2<f32>(forward_xz.y, -forward_xz.x);
    let half_offset = vertex_in.position.x - vertex_in.foot.x;
    vertex.position.x = vertex_in.foot.x + right_xz.x * half_offset;
    vertex.position.z = vertex_in.foot.y + right_xz.y * half_offset;
#endif
#endif

#ifdef VEGETATION_SWAY
#ifdef VERTEX_POSITIONS
    let w = wind_offset(vertex.position, vertex.sway, vertex_in.instance_index);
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
    out.previous_world_position = out.world_position;
#endif
#endif
#ifdef VEGETATION_FOOT
#ifndef PREPASS_PIPELINE
    if card_has_faded(vertex_in.position, vertex_in.foot, vertex_in.instance_index) {
        // Outside the view on every axis, so the whole card is clipped.
        out.position = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    }
#else
#ifdef DEPTH_PREPASS
    if card_has_faded(vertex_in.position, vertex_in.foot, vertex_in.instance_index) {
        // Outside the view on every axis, so the whole card is clipped.
        out.position = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    }
#endif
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

#ifdef VERTEX_OUTPUT_INSTANCE_INDEX
    out.instance_index = vertex_in.instance_index;
#endif

#ifdef VISIBILITY_RANGE_DITHER
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        vertex_in.instance_index, mesh_world_from_local[3]);
#endif

    return out;
}
