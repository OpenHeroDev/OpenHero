// Shared lightweight Z-prepass and shadow-map fragment shader for SWTOR lit
// materials. Skips `pbr_input_from_standard_material` and only evaluates
// `prepass_alpha_discard` (when `MAY_DISCARD` is defined) and `PLAYER_DISSOLVE`
// (when active on character materials).

#import bevy_pbr::{
    pbr_functions,
    pbr_prepass_functions,
    prepass_io,
}

#ifdef PLAYER_DISSOLVE
#import viewer::swtor_char_lighting::swtor_player_dissolve_should_discard

#ifdef SWTOR_DISSOLVE_UBER_HUEABLE
struct DissolveUniform {
    hue1: vec4<f32>,
    hue2: vec4<f32>,
    flags: u32,
    dissolve_factor: f32,
    _pad0: f32,
    _pad1: f32,
    reflection: vec4<f32>,
}
#endif
#ifdef SWTOR_DISSOLVE_SKIN
struct DissolveUniform {
    flush_tone: vec4<f32>,
    flesh_brightness: f32,
    dissolve_factor: f32,
    wrinkle_intensity: f32,
    flags: u32,
    wrinkle_mult1: vec4<f32>,
    wrinkle_mult2: vec4<f32>,
    normal_strength: f32,
    palette_flags: u32,
    _pad0: u32,
    _pad1: u32,
    palette1_hsbc: vec4<f32>,
    palette2_hsbc: vec4<f32>,
    palette1_spec: vec4<f32>,
    palette2_spec: vec4<f32>,
    palette1_metal_spec: vec4<f32>,
    palette2_metal_spec: vec4<f32>,
}
#endif
#ifdef SWTOR_DISSOLVE_HAIR
struct DissolveUniform {
    rim_width: f32,
    rim_strength: f32,
    dissolve_factor: f32,
    has_direction_map: u32,
    reflection_params: vec4<f32>,
    palette_flags: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
    palette1_hsbc: vec4<f32>,
    palette2_hsbc: vec4<f32>,
    palette1_spec: vec4<f32>,
    palette2_spec: vec4<f32>,
    palette1_metal_spec: vec4<f32>,
    palette2_metal_spec: vec4<f32>,
}
#endif
#ifdef SWTOR_DISSOLVE_EYE
struct DissolveUniform {
    flags: u32,
    dissolve_factor: f32,
    _pad0: u32,
    _pad1: u32,
    reflection_params: vec4<f32>,
}
#endif
#ifdef SWTOR_DISSOLVE_GARMENT
struct DissolveUniform {
    dissolve_factor: f32,
    has_gloss_map: u32,
    palette_flags: u32,
    _pad1: f32,
    reflection_params: vec4<f32>,
    palette1_hsbc: vec4<f32>,
    palette2_hsbc: vec4<f32>,
    palette1_spec: vec4<f32>,
    palette2_spec: vec4<f32>,
    palette1_metal_spec: vec4<f32>,
    palette2_metal_spec: vec4<f32>,
    palette1_metal_adj: vec4<f32>,
    palette2_metal_adj: vec4<f32>,
    palette_env_adjust: vec4<f32>,
    palette1_car_paint: vec4<f32>,
    palette2_car_paint: vec4<f32>,
}
#endif
#ifdef SWTOR_DISSOLVE_GARMENT_SCROLLING
struct DissolveUniform {
    flags: u32,
    dissolve_factor: f32,
    clock_offset: f32,
    palette_flags: u32,
    scroll_speed: vec4<f32>,
    reflection_params: vec4<f32>,
    palette1_hsbc: vec4<f32>,
    palette2_hsbc: vec4<f32>,
    palette1_spec: vec4<f32>,
    palette2_spec: vec4<f32>,
    palette1_metal_spec: vec4<f32>,
    palette2_metal_spec: vec4<f32>,
    palette1_metal_adj: vec4<f32>,
    palette2_metal_adj: vec4<f32>,
    palette_env_adjust: vec4<f32>,
    palette1_car_paint: vec4<f32>,
    palette2_car_paint: vec4<f32>,
}
#endif
#ifdef SWTOR_DISSOLVE_CREATURE
struct DissolveUniform {
    flush_tone: vec4<f32>,
    flags: u32,
    dissolve_factor: f32,
    _pad0: f32,
    _pad1: f32,
    reflection: vec4<f32>,
}
#endif

#ifdef BINDLESS
#import bevy_pbr::mesh_bindings::mesh

@group(#{MATERIAL_BIND_GROUP}) @binding(130)
var<storage> bound_indices: array<u32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(131)
var<storage> bound_materials: array<DissolveUniform>;

fn read_dissolve_factor(in: prepass_io::VertexOutput) -> f32 {
    let slot = mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    // Each character MaterialExtension uses bindless index_table(range(100..128)),
    // which is 28 u32s per slot with the uniform index at offset 0.
    let material_index = bound_indices[slot * 28u];
    return bound_materials[material_index].dissolve_factor;
}
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> dissolve_ext: DissolveUniform;

fn read_dissolve_factor(in: prepass_io::VertexOutput) -> f32 {
    return dissolve_ext.dissolve_factor;
}
#endif
#endif

fn prepass_discard(in: prepass_io::VertexOutput) {
#ifdef VISIBILITY_RANGE_DITHER
    pbr_functions::visibility_range_dither(in.position, in.visibility_range_dither);
#endif
#ifdef PLAYER_DISSOLVE
    if swtor_player_dissolve_should_discard(in.position.xy, read_dissolve_factor(in)) {
        discard;
    }
#endif
    pbr_prepass_functions::prepass_alpha_discard(in);
}

#ifdef PREPASS_FRAGMENT
@fragment
fn fragment(
    in: prepass_io::VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> prepass_io::FragmentOutput {
    prepass_discard(in);

    var out: prepass_io::FragmentOutput;
#ifdef UNCLIPPED_DEPTH_ORTHO_EMULATION
    out.frag_depth = in.unclipped_depth;
#endif
#ifdef NORMAL_PREPASS
    let n_len_sq = dot(in.world_normal, in.world_normal);
    let safe_n = select(
        vec3<f32>(0.0, 1.0, 0.0),
        in.world_normal * inverseSqrt(n_len_sq),
        n_len_sq > 1e-12,
    );
    let face_n = select(-safe_n, safe_n, is_front);
    out.normal = vec4<f32>(face_n * 0.5 + vec3<f32>(0.5), 1.0);
#endif
#ifdef MOTION_VECTOR_PREPASS
    out.motion_vector = pbr_prepass_functions::calculate_motion_vector(
        in.world_position,
        in.previous_world_position,
    );
#endif
    return out;
}
#else
@fragment
fn fragment(in: prepass_io::VertexOutput) {
    prepass_discard(in);
}
#endif
