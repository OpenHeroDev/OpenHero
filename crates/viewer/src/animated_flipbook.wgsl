// SWTOR's sprite-sheet `AnimatedFlipbook` / `AnimatedFlipbookAlphaBlend` /
// `AnimatedFlipbookHueable` / `AnimatedFlipbookAlphaBlendHueable` shaders.

#import bevy_pbr::{
    pbr_bindings::{material, base_color_texture, base_color_sampler},
    forward_io::FragmentOutput,
    mesh_view_bindings::globals,
    mesh_functions,
    view_transformations::position_world_to_clip,
}
#ifdef DEPTH_PREPASS
#ifndef PREPASS_PIPELINE
#import bevy_pbr::{
    prepass_utils::prepass_depth,
    view_transformations::depth_ndc_to_view_z,
}
#endif
#endif

const BLOOM_SHARE: f32 = 10.0;

struct Vertex {
    @builtin(instance_index) instance_index: u32,
    @location(0) position: vec3<f32>,
#ifdef AFB_NORMAL
    @location(1) normal: vec3<f32>,
#endif
#ifdef AFB_UV0
    @location(2) uv0: vec2<f32>,
#endif
}

struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv0: vec2<f32>,
}

@vertex
fn vertex(v: Vertex) -> Varyings {
    var out: Varyings;
    let world_from_local = mesh_functions::get_world_from_local(v.instance_index);
    out.world_position = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(v.position, 1.0));
    out.position = position_world_to_clip(out.world_position.xyz);
    out.world_normal = vec3<f32>(0.0, 1.0, 0.0);
#ifdef AFB_NORMAL
    out.world_normal = mesh_functions::mesh_normal_local_to_world(v.normal, v.instance_index);
#endif
    out.uv0 = vec2<f32>(0.5, 0.5);
#ifdef AFB_UV0
    out.uv0 = v.uv0;
#endif
    return out;
}

struct AnimatedFlipbookUniform {
    // x = columns, y = rows, z = variable_fps_mode, w = fps
    params: vec4<f32>,
    // x = start_frame, y = filter_range_begin, z = filter_range_end, w = render_start_time
    range: vec4<f32>,
    tint_color: vec4<f32>,
    flat_colour: vec4<f32>,
    // x = bloom.x, y = bloom.y, z = diffuse_alpha_max, w = alpha_ref
    bloom: vec4<f32>,
    // x = cross_fade_blend, y = enable_looping, z = using_range_filter, w = is_alpha_blend
    flags: vec4<f32>,
    // x = is_hueable, y = random_start_frame, z = instance_seed, w = unused
    hue_flags: vec4<f32>,
    hue0: vec4<f32>,
    hue1: vec4<f32>,
    hue2: vec4<f32>,
    hue3: vec4<f32>,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> fb: AnimatedFlipbookUniform;

fn eval_particle_hue(rgb: vec3<f32>) -> vec3<f32> {
    let lum = rgb.r * 0.33 + rgb.g * 0.34 + rgb.b * 0.33;
    let span0 = max(fb.hue1.w - fb.hue0.w, 0.0001);
    let span1 = max(fb.hue2.w - fb.hue1.w, 0.0001);
    let span2 = max(fb.hue3.w - fb.hue2.w, 0.0001);
    let t0 = clamp((lum - fb.hue0.w) / span0, 0.0, 1.0);
    let t1 = clamp((lum - fb.hue1.w) / span1, 0.0, 1.0);
    let t2 = clamp((lum - fb.hue2.w) / span2, 0.0, 1.0);
    let c01 = mix(fb.hue0.rgb, fb.hue1.rgb, t0);
    let c02 = mix(c01, fb.hue2.rgb, t1);
    if fb.hue3.w > fb.hue2.w + 0.0001 {
        return mix(c02, fb.hue3.rgb, t2);
    }
    return c02;
}

fn flipbook_tile_uv(uv_local: vec2<f32>, frame_abs: f32, cols: f32, rows: f32) -> vec2<f32> {
    let col = frame_abs - floor(frame_abs / cols) * cols;
    let row_unwrapped = floor(frame_abs / cols);
    let row = row_unwrapped - floor(row_unwrapped / rows) * rows;
    return uv_local * vec2<f32>(1.0 / cols, 1.0 / rows) + vec2<f32>(col / cols, row / rows);
}

@fragment
fn fragment(in: Varyings) -> FragmentOutput {
    let cols = max(floor(fb.params.x + 0.5), 1.0);
    let rows = max(floor(fb.params.y + 0.5), 1.0);
    let n_total = max(ceil(cols * rows), 1.0);

    let range_begin = select(0.0, clamp(floor(fb.range.y + 0.5), 0.0, n_total - 1.0), fb.flags.z > 0.5);
    let range_end = select(n_total - 1.0, clamp(floor(fb.range.z + 0.5), range_begin, n_total - 1.0), fb.flags.z > 0.5);
    let span = max(range_end - range_begin + 1.0, 1.0);

    let start_off = select(
        fb.range.x,
        floor(fract(abs(fb.hue_flags.z)) * span),
        fb.hue_flags.y > 0.5,
    );
    let t_rel = max(globals.time - fb.range.w, 0.0);
    let fps = max(fb.params.w, 0.0);
    let raw_frame = t_rel * fps + start_off;

    var f0 = 0.0;
    var f1 = 0.0;
    var blend_t = 0.0;
    if fb.flags.y > 0.5 {
        let base_f = floor(raw_frame);
        f0 = ((base_f % span) + span) % span;
        f1 = (f0 + 1.0) % span;
        blend_t = fract(raw_frame);
    } else {
        let clamped = clamp(raw_frame, 0.0, span - 1.0);
        f0 = floor(clamped);
        f1 = min(f0 + 1.0, span - 1.0);
        blend_t = fract(clamped);
    }

    let uv_local = fract(in.uv0);
    let tile_scale = vec2<f32>(1.0 / cols, 1.0 / rows);
    let uv_dx = dpdx(in.uv0) * tile_scale;
    let uv_dy = dpdy(in.uv0) * tile_scale;

    var sampled = textureSampleGrad(
        base_color_texture,
        base_color_sampler,
        flipbook_tile_uv(uv_local, range_begin + f0, cols, rows),
        uv_dx,
        uv_dy,
    );
    if fb.flags.x > 0.5 {
        let next_sample = textureSampleGrad(
            base_color_texture,
            base_color_sampler,
            flipbook_tile_uv(uv_local, range_begin + f1, cols, rows),
            uv_dx,
            uv_dy,
        );
        sampled = mix(sampled, next_sample, blend_t);
    }

    if sampled.a < fb.bloom.w {
        discard;
    }

    // DiffuseMap is sRGB; convert back to gamma before ParticleHue and tinting.
    var rgb = pow(max(sampled.rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    if fb.hue_flags.x > 0.5 {
        rgb = eval_particle_hue(rgb);
    }

    rgb = rgb * fb.flat_colour.rgb * fb.tint_color.rgb * material.base_color.rgb;
    var alpha = clamp(
        min(sampled.a * fb.tint_color.a, fb.bloom.z) * fb.flat_colour.a * material.base_color.a,
        0.0,
        1.0,
    );
#ifdef DEPTH_PREPASS
#ifndef PREPASS_PIPELINE
#ifndef AFB_OPAQUE
    let scene_ndc = prepass_depth(in.position, 0u);
    if scene_ndc > 0.00001 {
        let scene_z = depth_ndc_to_view_z(scene_ndc);
        let frag_z = depth_ndc_to_view_z(in.position.z);
        alpha = alpha * clamp((frag_z - scene_z) / 0.35, 0.0, 1.0);
    }
#endif
#endif
#endif

    let weight = fb.bloom.x + fb.bloom.y * BLOOM_SHARE;
    let linear_col = pow(max(rgb, vec3<f32>(0.0)), vec3<f32>(2.2)) * weight;

    var out: FragmentOutput;
#ifdef AFB_ADDITIVE
    out.color = vec4<f32>(linear_col * alpha, 0.0);
#else
#ifdef AFB_ALPHA_BLEND
    out.color = vec4<f32>(linear_col, alpha);
#else
#ifdef AFB_OPAQUE
    out.color = vec4<f32>(linear_col, alpha);
#else
    if fb.flags.w > 0.5 {
        out.color = vec4<f32>(linear_col, alpha);
    } else {
        out.color = vec4<f32>(linear_col * alpha, 0.0);
    }
#endif
#endif
#endif
    return out;
}
