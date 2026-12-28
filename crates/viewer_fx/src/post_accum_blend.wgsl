// Full-screen motion trail accumulation blend shader (`PostAccumBlend`).
//
// Samples the live back-buffer transmission texture along radial motion-streak
// offsets weighted by the active accumulation decay rate and blend weight.

#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
}
#ifdef BINDLESS
#import bevy_pbr::mesh_bindings::mesh
#endif

struct PostAccumBlendUniform {
    tint: vec4<f32>,
    decay_rate: f32,
    blend_weight: f32,
    enabled: u32,
    _pad0: u32,
}

#ifdef BINDLESS
struct PostAccumBlendIndices {
    material: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var<storage> accum_indices: array<PostAccumBlendIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var<storage> accum_materials: array<PostAccumBlendUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> accum_ext: PostAccumBlendUniform;
#endif

@fragment
fn fragment(
    vertex_output: VertexOutput,
) -> FragmentOutput {
    var out: FragmentOutput;
#ifdef BINDLESS
    let slot = mesh[vertex_output.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let accum_ext = accum_materials[accum_indices[slot].material];
#endif
    if accum_ext.enabled == 0u || accum_ext.blend_weight <= 0.004 {
        discard;
    }
    let w = clamp(accum_ext.decay_rate, 0.0, 0.99) * clamp(accum_ext.blend_weight, 0.0, 1.0);
    // While an upscaler is on, the main pass fills only the top left
    // `main_pass_viewport.zw` pixels of the view's textures. `content` is
    // that corner's share of the full texture, `screen_uv` runs from 0 to 1
    // across the drawn picture, and texture reads scale it back by
    // `content`. Without an upscaler `content` is 1.
    let content = view.main_pass_viewport.zw / max(view.viewport.zw, vec2<f32>(1.0, 1.0));
    let screen_uv = (vertex_output.position.xy - view.main_pass_viewport.xy)
        / max(view.main_pass_viewport.zw, vec2<f32>(1.0, 1.0));
    let from_center = screen_uv - vec2<f32>(0.5, 0.5);
    let radial = length(from_center);
#ifdef SCREEN_SPACE_TRANSMISSION
    var accum = vec3<f32>(0.0);
    var weight_sum = 0.0;
    let step_scale = 0.018 * w;
    let decay = max(accum_ext.decay_rate, 0.1);
    var tap_w = decay;
    for (var i = 1; i <= 5; i = i + 1) {
        let fi = f32(i);
        let tap_uv = clamp(
            screen_uv - from_center * (fi * step_scale),
            vec2<f32>(0.001, 0.001),
            vec2<f32>(0.999, 0.999),
        ) * content;
        accum += textureSampleLevel(
            bevy_pbr::mesh_view_bindings::view_transmission_texture,
            bevy_pbr::mesh_view_bindings::view_transmission_sampler,
            tap_uv,
            0.0,
        ).rgb * tap_w;
        weight_sum += tap_w;
        tap_w *= decay;
    }
    let trail_rgb = (accum / max(weight_sum, 0.001)) * accum_ext.tint.rgb;
    let alpha = clamp(w * (0.28 + 0.52 * smoothstep(0.08, 0.65, radial)), 0.0, 0.85);
    out.color = vec4<f32>(trail_rgb, alpha);
#else
    let alpha = clamp(w * 0.25 * smoothstep(0.15, 0.75, radial), 0.0, 0.45);
    out.color = vec4<f32>(accum_ext.tint.rgb * 0.4, alpha);
#endif
    return out;
}
