// Hologram shader for OpenHero holocall actors and props.
//
// Drawn in the main pass with alpha blending, matching SWTOR's `Holo` effect:
// - `Clock`-driven horizontal scanline UV glitch and static band from `vPos.y`.
// - Luma clip `dot(0.3333, tex) - 0.0001 < 0`.
// - `max(r, g, b)` mapped across the four-stop `projectorHue3..0` ramp.
// - Screen-space `vPos.y` sine scanlines (`vPos.y * 0.0795775`).
// - Output alpha `tex.a * 0.6`.

#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions::alpha_discard,
    pbr_types::STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT,
    mesh_view_bindings::globals,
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

struct HologramMaterialUniform {
    tint: vec4<f32>,
    projector_hue0: vec4<f32>,
    projector_hue1: vec4<f32>,
    projector_hue2: vec4<f32>,
    projector_hue3: vec4<f32>,
    scanline_color: vec4<f32>,
    scanline_density: f32,
    scanline_speed: f32,
    rim_power: f32,
    intensity: f32,
    core_intensity: f32,
    flicker_amount: f32,
    _pad0: f32,
    _pad1: f32,
}

#ifdef BINDLESS
struct HologramIndices {
    material: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var<storage> holo_indices: array<HologramIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var<storage> holo_materials: array<HologramMaterialUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> holo_ext: HologramMaterialUniform;
#endif

const TAU: f32 = 6.28318530718;
const PI: f32 = 3.14159265359;

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let lo = clamped / 12.92;
    let hi = pow((clamped + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, clamped <= vec3<f32>(0.04045));
}

// Four-stop projector ramp driven by `max(r, g, b)`:
// `hue3` at 0, `hue2` at 1/3, `hue1` at 2/3, `hue0` at 1.
fn hue_ramp(max_c: f32, holo_ext: HologramMaterialUniform) -> vec3<f32> {
    let t0 = clamp(max_c * 3.0, 0.0, 1.0);
    let t1 = clamp((max_c - 0.3333) * 3.0, 0.0, 1.0);
    let t2 = clamp((max_c - 0.6666) * 3.0, 0.0, 1.0);
    let a = mix(holo_ext.projector_hue3.rgb, holo_ext.projector_hue2.rgb, t0);
    let b = mix(a, holo_ext.projector_hue1.rgb, t1);
    return mix(b, holo_ext.projector_hue0.rgb, t2);
}

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) _is_front: bool,
) -> FragmentOutput {
#ifdef BINDLESS
    let slot = mesh[vertex_output.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let mat_idx = material_indices[slot];
    let material = material_array[mat_idx.material];
    let holo_ext = holo_materials[holo_indices[slot].material];
#endif
    let y_px = vertex_output.position.y;
    let time = globals.time;

    // `Clock` + `vPos.y` horizontal glitch offset and rare static band.
    let p_a = fract((time - y_px * 0.02) * 0.397887 + 0.5) * TAU - PI;
    let p_b = fract((time - y_px * 6.0) * 0.159155 + 0.5) * TAU - PI;
    let s_a = sin(p_a);
    let s_b = sin(p_b);
    let glitch_gate = select(0.0, 1.0, s_a >= 0.99937);
    let glitch_u = glitch_gate * (s_a * 0.02 - 0.01);
    let static_band = select(vec3<f32>(0.0), holo_ext.scanline_color.rgb, s_b >= 0.99937);

    var tex_sample = material.base_color;
#ifdef VERTEX_UVS
    if (material.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
        let uv_glitched = vec2<f32>(vertex_output.uv.x + glitch_u, vertex_output.uv.y);
#ifdef BINDLESS
        tex_sample = textureSample(bindless_textures_2d[mat_idx.base_color_texture], bindless_samplers_filtering[mat_idx.base_color_sampler], uv_glitched);
#else
        tex_sample = textureSample(base_color_texture, base_color_sampler, uv_glitched);
#endif
    }
#endif
    let base = alpha_discard(material, tex_sample);

    let tex_rgb = pow(clamp(base.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));
    if dot(tex_rgb, vec3<f32>(0.3333)) < 0.0001 {
        discard;
    }

    let max_c = max(tex_rgb.r, max(tex_rgb.g, tex_rgb.b));
    let ramp_col = hue_ramp(max_c, holo_ext) * holo_ext.tint.rgb;

    // Screen-space `vPos.y` scanlines.
    let scan_phase = fract(y_px * 0.0795775 + 0.5) * TAU - PI;
    let scan = pow(abs(sin(scan_phase)), max(holo_ext.scanline_density * 0.02, 1.0)) * 2.0;
    let holo_col = (ramp_col + static_band) * scan;
    let rgb = mix(tex_rgb, holo_col, 0.5) * (1.0 + holo_ext.intensity * 0.1);
    let alpha = clamp(base.a * 0.6, 0.0, 1.0);

    var out: FragmentOutput;
    out.color = vec4<f32>(srgb_to_linear(rgb), alpha);
    return out;
}
