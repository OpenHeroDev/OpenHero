// SWTOR's sprite-sheet `AnimatedFlipbook` / `AnimatedFlipbookAlphaBlend` /
// `AnimatedFlipbookHueable` / `AnimatedFlipbookAlphaBlendHueable` shaders.

#import bevy_pbr::{
    forward_io::FragmentOutput,
    mesh_view_bindings::globals,
    mesh_functions,
    view_transformations::position_world_to_clip,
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
#ifndef PREPASS_PIPELINE
#import bevy_pbr::{
    prepass_utils::prepass_depth,
    view_transformations::depth_ndc_to_view_z,
}
#endif
#endif

// The game draws a see-through effect into two targets. The picture gets the
// colour times the first bloom number of the material. A bloom target gets the
// colour times the second number, and its blurred copy is added to the picture
// later. There is no second target here, so the bloom part is drawn in place,
// sharp instead of blurred.
//
// This is how much of the bloom part comes back to the pixels it came from. The
// three blurred tiers weigh 1.5 together. A strip 40 pixels wide on a screen
// 1080 pixels high keeps 1.2 of that, a strip 10 pixels wide keeps 0.5, and a
// surface wider than 150 pixels keeps all of it. The numbers are for a room
// whose bloom intensity is 1.
const BLOOM_RETURN: f32 = 1.2;

// The game adds light to the picture's display values, and the blending here
// adds linear light. The same step in display values is more linear light over
// a lit wall than over black. An additive effect therefore adds the light that
// gives the game's step over a wall of this display value.
const ADD_OVER: f32 = 0.1;

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let v = max(c, vec3<f32>(0.0));
    return select(pow((v + 0.055) / 1.055, vec3<f32>(2.4)), v / 12.92, v <= vec3<f32>(0.04045));
}

fn to_display(c: vec3<f32>) -> vec3<f32> {
    let v = max(c, vec3<f32>(0.0));
    return select(1.055 * pow(v, vec3<f32>(1.0 / 2.4)) - 0.055, v * 12.92, v <= vec3<f32>(0.0031308));
}

// A see-through effect's colour in display values, with its bloom part. Neither
// of the game's targets holds more than 1.
fn see_through_colour(colour: vec3<f32>, bloom: vec2<f32>) -> vec3<f32> {
    let c = clamp(colour, vec3<f32>(0.0), vec3<f32>(1.0));
    return min(c * bloom.x, vec3<f32>(1.0)) + min(c * bloom.y, vec3<f32>(1.0)) * BLOOM_RETURN;
}

// The linear light an additive effect adds to the picture.
fn added_light(colour: vec3<f32>, alpha: f32) -> vec3<f32> {
    let wall = vec3<f32>(ADD_OVER);
    return to_linear(wall + colour * alpha) - to_linear(wall);
}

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
#ifdef BINDLESS
    @location(3) @interpolate(flat) instance_index: u32,
#endif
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
#ifdef BINDLESS
    out.instance_index = v.instance_index;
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

#ifdef BINDLESS
struct AnimatedFlipbookIndices {
    material: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var<storage> fb_indices: array<AnimatedFlipbookIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var<storage> fb_materials: array<AnimatedFlipbookUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> fb: AnimatedFlipbookUniform;
#endif

fn eval_particle_hue(
    rgb: vec3<f32>,
    hue0: vec4<f32>,
    hue1: vec4<f32>,
    hue2: vec4<f32>,
    hue3: vec4<f32>,
) -> vec3<f32> {
    let lum = rgb.r * 0.33 + rgb.g * 0.34 + rgb.b * 0.33;
    let span0 = max(hue1.w - hue0.w, 0.0001);
    let span1 = max(hue2.w - hue1.w, 0.0001);
    let span2 = max(hue3.w - hue2.w, 0.0001);
    let t0 = clamp((lum - hue0.w) / span0, 0.0, 1.0);
    let t1 = clamp((lum - hue1.w) / span1, 0.0, 1.0);
    let t2 = clamp((lum - hue2.w) / span2, 0.0, 1.0);
    let c01 = mix(hue0.rgb, hue1.rgb, t0);
    let c02 = mix(c01, hue2.rgb, t1);
    if hue3.w > hue2.w + 0.0001 {
        return mix(c02, hue3.rgb, t2);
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
#ifdef BINDLESS
    let slot = mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let mat_idx = material_indices[slot];
    let material = material_array[mat_idx.material];
    let fb = fb_materials[fb_indices[slot].material];
#endif
    let cols = max(floor(fb.params.x + 0.5), 1.0);
    let rows = max(floor(fb.params.y + 0.5), 1.0);
    let n_total = max(ceil(cols * rows), 1.0);

    let range_begin = select(0.0, clamp(floor(fb.range.y + 0.5), 0.0, n_total - 1.0), fb.flags.z > 0.5);
    let range_end = select(n_total - 1.0, clamp(floor(fb.range.z + 0.5), range_begin, n_total - 1.0), fb.flags.z > 0.5);
    let span = max(range_end - range_begin + 1.0, 1.0);

    // The first frame counts from 1. A random start picks any frame of the range.
    let start = select(
        fb.range.x,
        range_begin + floor(fract(abs(fb.hue_flags.z)) * span),
        fb.hue_flags.y > 0.5,
    );
    let fps = max(fb.params.w, 0.0);
    var played = max(globals.time - fb.range.w, 0.0) * fps + start - 1.0;
    if fb.flags.y < 0.5 {
        // Without looping the last frame stays.
        played = min(played, span - 1.0);
    }
    if floor(abs(fb.params.z)) == 3.0 {
        // Plays forward and then backward.
        let last = span - 1.0;
        let turn = max(2.0 * last, 1.0);
        played = last - abs(played % turn - last) + 0.5;
    }
    let whole = floor(played);
    let blend_t = played - whole;
    let f0 = ((whole % span) + span) % span;
    let f1 = (f0 + 1.0) % span;

    let uv_local = fract(in.uv0);
    let tile_scale = vec2<f32>(1.0 / cols, 1.0 / rows);
    let uv_dx = dpdx(in.uv0) * tile_scale;
    let uv_dy = dpdy(in.uv0) * tile_scale;

#ifdef BINDLESS
    var sampled = textureSampleGrad(
        bindless_textures_2d[mat_idx.base_color_texture],
        bindless_samplers_filtering[mat_idx.base_color_sampler],
        flipbook_tile_uv(uv_local, range_begin + f0, cols, rows),
        uv_dx,
        uv_dy,
    );
    if fb.flags.x > 0.5 {
        let next_sample = textureSampleGrad(
            bindless_textures_2d[mat_idx.base_color_texture],
            bindless_samplers_filtering[mat_idx.base_color_sampler],
            flipbook_tile_uv(uv_local, range_begin + f1, cols, rows),
            uv_dx,
            uv_dy,
        );
        sampled = mix(sampled, next_sample, blend_t);
    }
#else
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
#endif

    if sampled.a < fb.bloom.w {
        discard;
    }

    // The texture is decoded to linear light as it is sampled. The hues and tints
    // work on display values, so it is turned back.
    var rgb = to_display(sampled.rgb);
    if fb.hue_flags.x > 0.5 {
        rgb = eval_particle_hue(rgb, fb.hue0, fb.hue1, fb.hue2, fb.hue3);
    }

    // The game uses only the red, green and blue of the flat colour. The base
    // colour is the effect's own tint and fade, stored as linear light.
    rgb = rgb * fb.flat_colour.rgb * fb.tint_color.rgb * to_display(material.base_color.rgb);
    var alpha = clamp(
        min(sampled.a * fb.tint_color.a, fb.bloom.z) * material.base_color.a,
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

    var out: FragmentOutput;
#ifdef AFB_ADDITIVE
    out.color = vec4<f32>(added_light(see_through_colour(rgb, fb.bloom.xy), alpha), 0.0);
#else
#ifdef AFB_ALPHA_BLEND
    out.color = vec4<f32>(to_linear(see_through_colour(rgb, fb.bloom.xy)), alpha);
#else
#ifdef AFB_OPAQUE
    // A solid effect draws its plain colour. Its alpha says how much it blooms.
#ifdef AFB_COVERAGE_ALPHA
    out.color = vec4<f32>(to_linear(rgb), alpha);
#else
    out.color = vec4<f32>(to_linear(rgb), alpha * clamp(fb.bloom.y, 0.0, 1.0));
#endif
#else
    let seen = see_through_colour(rgb, fb.bloom.xy);
    if fb.flags.w > 0.5 {
        out.color = vec4<f32>(to_linear(seen), alpha);
    } else {
        out.color = vec4<f32>(added_light(seen, alpha), 0.0);
    }
#endif
#endif
#endif
    return out;
}
