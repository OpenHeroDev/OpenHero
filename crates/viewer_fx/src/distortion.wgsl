// Screen-space heat-haze / shockwave distortion shader (`Distortion`).
//
// Samples primary and optional secondary distortion maps (`diffuseMapSampler`,
// `mask_tex`), pans/rotates UVs using `pan_rot_uvscale`, and computes Fresnel
// shimmer and refractive tint modulation.

#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::{globals, view},
    pbr_types::STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT,
}
#ifdef BINDLESS
#import bevy_pbr::{
    mesh_bindings::mesh,
    pbr_bindings::{material_indices, material_array},
}
#import bevy_render::bindless::{
    bindless_samplers_filtering,
    bindless_textures_2d,
}
#else
#import bevy_pbr::pbr_bindings::{material, base_color_texture, base_color_sampler}
#endif

#ifdef DEPTH_PREPASS
#import bevy_pbr::prepass_utils::prepass_depth
#endif

struct DistortionUniform {
    pan_xy_rot_z_scale_w: vec4<f32>,
    strength_alpha_max: vec4<f32>,
    fresnel_hue0: vec4<f32>,
    has_second_map: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

#ifdef BINDLESS
struct DistortionIndices {
    material: u32,
    dist_map2_tex: u32,
    dist_map2_sampler: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var<storage> dist_indices: array<DistortionIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var<storage> dist_materials: array<DistortionUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> dist_ext: DistortionUniform;

@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var dist_map2_tex: texture_2d<f32>;

@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var dist_map2_sampler: sampler;
#endif

@fragment
fn fragment(
    vertex_output: VertexOutput,
) -> FragmentOutput {
    var out: FragmentOutput;
#ifdef BINDLESS
    let slot = mesh[vertex_output.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let mat_idx = material_indices[slot];
    let material = material_array[mat_idx.material];
    let dist_idx = dist_indices[slot];
    let dist_ext = dist_materials[dist_idx.material];
#endif
    var base = material.base_color;
#ifdef VERTEX_COLORS
    base = base * vertex_output.color;
#endif
#ifdef VERTEX_UVS_A
    if (material.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
        let uv = (material.uv_transform * vec3<f32>(vertex_output.uv, 1.0)).xy;
#ifdef BINDLESS
        base = base * textureSample(bindless_textures_2d[mat_idx.base_color_texture], bindless_samplers_filtering[mat_idx.base_color_sampler], uv);
#else
        base = base * textureSample(base_color_texture, base_color_sampler, uv);
#endif
    }
#endif
    let t = globals.time;
    let scale = max(dist_ext.pan_xy_rot_z_scale_w.w, 0.01);
    let ang = dist_ext.pan_xy_rot_z_scale_w.z * t;
    let ca = cos(ang);
    let sa = sin(ang);
    let centered = (vertex_output.uv - vec2<f32>(0.5, 0.5)) * scale;
    let rot_uv = vec2<f32>(
        centered.x * ca - centered.y * sa,
        centered.x * sa + centered.y * ca,
    ) + vec2<f32>(0.5, 0.5) + dist_ext.pan_xy_rot_z_scale_w.xy * t;

    var mask_val = 1.0;
    if dist_ext.has_second_map != 0u {
#ifdef BINDLESS
        mask_val = textureSample(bindless_textures_2d[dist_idx.dist_map2_tex], bindless_samplers_filtering[dist_idx.dist_map2_sampler], rot_uv).a;
#else
        mask_val = textureSample(dist_map2_tex, dist_map2_sampler, rot_uv).a;
#endif
    }

    var depth_fade = 1.0;
#ifdef DEPTH_PREPASS
    let scene_z = prepass_depth(vertex_output.position, 0u);
    // Reverse-Z: larger Z is closer to the camera. Discard occluded fragments and
    // softly attenuate distortion right at solid-geometry intersections.
    if vertex_output.position.z < scene_z {
        discard;
    }
    let z_diff = max(vertex_output.position.z - scene_z, 0.0);
    depth_fade = smoothstep(0.0, 0.0025, z_diff);
#endif

    let n = normalize(vertex_output.world_normal);
    let v = normalize(view.world_position - vertex_output.world_position.xyz);
    let fresnel = pow(1.0 - clamp(abs(dot(n, v)), 0.0, 1.0), 2.0);
    let alpha = clamp(
        base.a * mask_val * dist_ext.strength_alpha_max.y * (0.35 + 0.65 * fresnel) * depth_fade,
        0.0,
        1.0,
    );
    if alpha < 0.0078125 {
        discard;
    }
    let shimmer = (base.rgb * 2.0 - vec3<f32>(1.0)) * dist_ext.strength_alpha_max.x;
    var refracted = dist_ext.fresnel_hue0.rgb * (0.5 + 0.5 * fresnel) + abs(shimmer) * 0.35;
#ifdef SCREEN_SPACE_TRANSMISSION
    // While an upscaler is on, the main pass fills only the top left
    // `main_pass_viewport.zw` pixels of the full-size transmission texture,
    // so the refracted read is kept inside that corner. Without an upscaler
    // the corner is the whole texture.
    let full_size = max(view.viewport.zw, vec2<f32>(1.0, 1.0));
    let content = view.main_pass_viewport.zw / full_size;
    let screen_uv = clamp(
        vertex_output.position.xy / full_size
            + shimmer.xy * 0.035 * alpha * content,
        vec2<f32>(0.001, 0.001) * content,
        vec2<f32>(0.999, 0.999) * content,
    );
    let bg = textureSampleLevel(
        bevy_pbr::mesh_view_bindings::view_transmission_texture,
        bevy_pbr::mesh_view_bindings::view_transmission_sampler,
        screen_uv,
        0.0,
    ).rgb;
    refracted = mix(bg, bg + refracted * 0.35, clamp(fresnel * 0.65 + 0.15, 0.0, 1.0));
#endif
    out.color = vec4<f32>(refracted, alpha);
    return out;
}
