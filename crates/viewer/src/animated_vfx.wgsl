// SWTOR's three-layer `AnimatedVFX` / `AnimatedVFXAlphaBlend` / `AnimatedVFXHueable`
// / `AnimatedVFXAlphaBlendHueable` shaders.

#import bevy_pbr::{
    forward_io::FragmentOutput,
    pbr_functions::calculate_view,
    mesh_view_bindings::{globals, view},
    mesh_functions,
    view_transformations::position_world_to_clip,
}
#import viewer::swtor_tex::tex_sample
#import viewer::swtor_lighting::swtor_apply_fog_no_sky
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

const PI: f32 = 3.14159265;
const TAU: f32 = 6.28318530;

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
#ifdef AVFX_NORMAL
    @location(1) normal: vec3<f32>,
#endif
#ifdef AVFX_UV0
    @location(2) uv0: vec2<f32>,
#endif
#ifdef VERTEX_COLORS
    @location(3) color: vec4<f32>,
#endif
}

struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv0: vec2<f32>,
    @location(3) object_origin: vec3<f32>,
#ifdef BINDLESS
    @location(4) @interpolate(flat) instance_index: u32,
#endif
#ifdef VERTEX_COLORS
    @location(5) color: vec4<f32>,
#endif
    @location(6) @interpolate(flat) clock_offset: f32,
}

@vertex
fn vertex(v: Vertex) -> Varyings {
    var out: Varyings;
    let world_from_local = mesh_functions::get_world_from_local(v.instance_index);
    out.world_position = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(v.position, 1.0));
    out.object_origin = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(0.0, 0.0, 0.0, 1.0)).xyz;
    out.position = position_world_to_clip(out.world_position.xyz);
    out.world_normal = vec3<f32>(0.0, 1.0, 0.0);
#ifdef AVFX_NORMAL
    out.world_normal = mesh_functions::mesh_normal_local_to_world(v.normal, v.instance_index);
#endif
    out.uv0 = vec2<f32>(0.5, 0.5);
#ifdef AVFX_UV0
    out.uv0 = v.uv0;
#endif
#ifdef BINDLESS
    out.instance_index = v.instance_index;
#endif
#ifdef VERTEX_COLORS
    out.color = v.color;
#endif
    out.clock_offset = bitcast<f32>(mesh_functions::get_tag(v.instance_index));
    return out;
}

struct AnimatedVfxUniform {
    layer1_hsla: vec4<f32>,
    layer1_pan: vec4<f32>,
    layer1_rot: vec4<f32>,
    layer1_tint_dist: vec4<f32>,
    layer2_hsla: vec4<f32>,
    layer2_pan: vec4<f32>,
    layer2_rot: vec4<f32>,
    layer2_tint_dist: vec4<f32>,
    layer3_hsla: vec4<f32>,
    layer3_pan: vec4<f32>,
    layer3_rot: vec4<f32>,
    layer3_tint_dist: vec4<f32>,
    layer1_tile: vec4<f32>,
    layer3_tile: vec4<f32>,
    dist_pan: vec4<f32>,
    dist_rot: vec4<f32>,
    projection_modes: vec4<f32>,
    layer_blend_modes: vec4<f32>,
    fresnel_params: vec4<f32>,
    fresnel_blend_modes: vec4<f32>,
    fresnel_hue0: vec4<f32>,
    fresnel_hue1: vec4<f32>,
    flat_colour: vec4<f32>,
    // x = bloom.x, y = bloom.y, z = diffuse_alpha_max, w = alpha_ref
    bloom: vec4<f32>,
    // x = layer2_enable, y = layer3_enable, z = distortion_enable, w = fresnel_enable
    flags0: vec4<f32>,
    // x = l1_tint_only, y = l1_alpha_invert, z = l1_ignore_alpha, w = is_alpha_blend
    flags1: vec4<f32>,
    // x = l2_tint_only, y = l2_alpha_invert, z = l2_ignore_alpha, w = is_hueable
    flags2: vec4<f32>,
    // x = l3_tint_only, y = l3_alpha_invert, z = l3_ignore_alpha, w = has_rotation_map
    flags3: vec4<f32>,
    hue0: vec4<f32>,
    hue1: vec4<f32>,
    hue2: vec4<f32>,
    hue3: vec4<f32>,
    clock_offset: f32,
    fog_opaque: f32,
    has_room_ramp: f32,
    _pad_clock2: f32,
}

#ifdef BINDLESS
struct AnimatedVfxIndices {
    material: u32,
    rotation_map1_texture: u32,
    rotation_map1_sampler: u32,
    layer2_texture: u32,
    layer2_sampler: u32,
    layer3_texture: u32,
    layer3_sampler: u32,
    room_ramp: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(108)
var<storage> vfx_indices: array<AnimatedVfxIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(109)
var<storage> vfx_materials: array<AnimatedVfxUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> vfx: AnimatedVfxUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var rotation_map1_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var rotation_map1_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var layer2_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var layer2_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var layer3_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
var layer3_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(107)
var room_ramp: texture_2d<f32>;
#endif

fn project_uv(
    mode_raw: f32,
    uv0: vec2<f32>,
    world_pos: vec3<f32>,
    object_origin: vec3<f32>,
    n: vec3<f32>,
    v: vec3<f32>,
) -> vec2<f32> {
    let mode = i32(floor(mode_raw));
    if mode == 2 {
        let q = uv0 - vec2<f32>(0.5, 0.5);
        return vec2<f32>(length(q), fract(atan2(q.y, q.x) / TAU));
    }
    if mode == 3 {
        let p = world_pos - object_origin;
        return vec2<f32>(fract(atan2(p.z, p.x) / TAU), -10.0 * p.y);
    }
    if mode == 4 {
        let r = normalize(reflect(-v, n));
        return vec2<f32>((atan2(r.z, r.x) + PI) / TAU, asin(clamp(r.y, -1.0, 1.0)) / PI);
    }
    if mode == 5 {
        let p = (world_pos - object_origin) * 10.0;
        let an = abs(n);
        let w = pow(an, vec3<f32>(64.0));
        let wn = w / max(w.x + w.y + w.z, 1e-6);
        let uv_x = vec2<f32>(p.z * sign(n.x), -p.y);
        let uv_y = vec2<f32>(p.x, p.z * sign(n.y));
        let uv_z = vec2<f32>(p.x * sign(n.z), -p.y);
        return uv_x * wn.x + uv_y * wn.y + uv_z * wn.z;
    }
    return uv0;
}

fn animate_uv(base_uv: vec2<f32>, pan: vec4<f32>, rot: vec4<f32>, tile: vec2<f32>, t: f32) -> vec2<f32> {
    let angle = fract(rot.w * t + rot.z / 360.0 + 0.5) * TAU - PI;
    let c = cos(angle);
    let s = sin(angle);
    let d = base_uv - rot.xy;
    let rotated = vec2<f32>(d.x * c - d.y * s, d.x * s + d.y * c);
    return rotated * tile + rot.xy + vec2<f32>(pan.x + t * pan.z, -pan.y - t * pan.w);
}

fn apply_hsla(rgb_in: vec3<f32>, a_in: f32, hsla: vec4<f32>, alpha_invert: f32) -> vec4<f32> {
    let a = clamp(mix(a_in, 1.0 - a_in, alpha_invert) * hsla.w, 0.0, 1.0);
    if abs(hsla.x) < 1e-4 && abs(hsla.y - 1.0) < 1e-4 {
        return vec4<f32>(rgb_in * hsla.z, a);
    }
    let luma = dot(rgb_in, vec3<f32>(0.299, 0.587, 0.114));
    let sat = mix(vec3<f32>(luma), rgb_in, hsla.y);
    let angle = fract(hsla.x + 0.5) * TAU - PI;
    let c = cos(angle);
    let s = sin(angle);
    let k = (1.0 - c) / 3.0;
    let row = vec3<f32>(c + k, s * 0.57735 + k, -s * 0.57735 + k);
    let hrot = vec3<f32>(dot(sat, row), dot(sat.yzx, row), dot(sat.zxy, row));
    let rgb = hrot * hsla.z;
    return vec4<f32>(rgb, a);
}

fn blend_row(idx_raw: f32) -> vec4<f32> {
    let idx = i32(floor(idx_raw));
    if idx == 0 { return vec4<f32>(1.0, 0.0, 0.0, 0.0); }
    if idx == 1 { return vec4<f32>(1.0, 0.0, 0.0, 1.0); }
    if idx == 2 { return vec4<f32>(1.0, 1.0, 0.0, 0.0); }
    if idx == 3 { return vec4<f32>(1.0, -1.0, 0.0, 0.0); }
    if idx == 4 { return vec4<f32>(0.0, 0.0, 1.0, 0.0); }
    if idx == 5 { return vec4<f32>(0.0, 0.0, 2.0, 0.0); }
    if idx == 6 { return vec4<f32>(0.0, 1.0, 0.0, 0.0); }
    return vec4<f32>(0.0, 0.0, 0.0, 0.0);
}

fn blend_layer(dst: vec4<f32>, src: vec4<f32>, color_idx: f32, alpha_idx: f32) -> vec4<f32> {
    let cr = blend_row(color_idx);
    let ar = blend_row(alpha_idx);
    let base_w = mix(cr.x, 1.0 - src.a, cr.w);
    let lay_w = mix(cr.y, src.a, cr.w);
    let rgb = clamp(base_w * dst.rgb + lay_w * src.rgb + cr.z * dst.rgb * src.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let a = clamp(dst.a * ar.x + src.a * ar.y + dst.a * src.a * ar.z, 0.0, 1.0);
    return vec4<f32>(rgb, a);
}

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

@fragment
fn fragment(in: Varyings) -> FragmentOutput {
#ifdef BINDLESS
    let slot = mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let mat_idx = material_indices[slot];
    let material = material_array[mat_idx.material];
    let vfx_idx = vfx_indices[slot];
    let vfx = vfx_materials[vfx_idx.material];
    let rotation_map1_texture = vfx_idx.rotation_map1_texture;
    let rotation_map1_sampler = vfx_idx.rotation_map1_sampler;
    let layer2_texture = vfx_idx.layer2_texture;
    let layer2_sampler = vfx_idx.layer2_sampler;
    let layer3_texture = vfx_idx.layer3_texture;
    let layer3_sampler = vfx_idx.layer3_sampler;
    let room_ramp = vfx_idx.room_ramp;
#endif
    let t = globals.time + vfx.clock_offset + in.clock_offset;
    let n = normalize(in.world_normal);
    let is_ortho = view.clip_from_view[3].w == 1.0;
    let view_vec = calculate_view(in.world_position, is_ortho);

    var dist_normal = vec3<f32>(0.0, 0.0, 0.0);
#ifdef AVFX_DISTORTION
    if vfx.flags3.w > 0.5 {
        let base_duv = project_uv(vfx.projection_modes.w, in.uv0, in.world_position.xyz, in.object_origin, n, view_vec);
        let duv = animate_uv(base_duv, vfx.dist_pan, vfx.dist_rot, vfx.layer3_tile.zw, t);
        let d_sample = tex_sample(rotation_map1_texture, rotation_map1_sampler, duv);
        dist_normal = vec3<f32>(d_sample.wy * 2.0 - 1.0, d_sample.z);
    }
    let dist = dist_normal.xy;
#endif

    // The layers blend in display values. Layer 1's texture is decoded to linear
    // light as it is sampled, so it is turned back. Layers 2 and 3 are read as stored.
    let base_uv1 = project_uv(vfx.projection_modes.x, in.uv0, in.world_position.xyz, in.object_origin, n, view_vec);
    var uv1 = animate_uv(base_uv1, vfx.layer1_pan, vfx.layer1_rot, vfx.layer1_tile.xy, t);
#ifdef AVFX_DISTORTION
    uv1 += dist * vfx.layer1_tint_dist.w;
#endif
#ifdef BINDLESS
    let s1 = textureSample(bindless_textures_2d[mat_idx.base_color_texture], bindless_samplers_filtering[mat_idx.base_color_sampler], uv1);
#else
    let s1 = textureSample(base_color_texture, base_color_sampler, uv1);
#endif
    let s1_gamma = vec4<f32>(to_display(s1.rgb), s1.a);
    let rgb1_raw = mix(s1_gamma.rgb * vfx.layer1_tint_dist.rgb, vfx.layer1_tint_dist.rgb, vfx.flags1.x);
    let a1_raw = mix(s1_gamma.a, 1.0, vfx.flags1.z);
    var acc = apply_hsla(rgb1_raw, a1_raw, vfx.layer1_hsla, vfx.flags1.y);

#ifdef AVFX_LAYER2
    // Layer 2 (AnimatedTexture1)
    let base_uv2 = project_uv(vfx.projection_modes.y, in.uv0, in.world_position.xyz, in.object_origin, n, view_vec);
    var uv2 = animate_uv(base_uv2, vfx.layer2_pan, vfx.layer2_rot, vfx.layer1_tile.zw, t);
#ifdef AVFX_DISTORTION
    uv2 += dist * vfx.layer2_tint_dist.w;
#endif
    let s2 = tex_sample(layer2_texture, layer2_sampler, uv2);
    let rgb2_raw = mix(s2.rgb * vfx.layer2_tint_dist.rgb, vfx.layer2_tint_dist.rgb, vfx.flags2.x);
    let a2_raw = mix(s2.a, 1.0, vfx.flags2.z);
    let l2 = apply_hsla(rgb2_raw, a2_raw, vfx.layer2_hsla, vfx.flags2.y);
    acc = blend_layer(acc, l2, vfx.layer_blend_modes.x, vfx.layer_blend_modes.y);
#endif

#ifdef AVFX_LAYER3
    // Layer 3 (AnimatedTexture2)
    let base_uv3 = project_uv(vfx.projection_modes.z, in.uv0, in.world_position.xyz, in.object_origin, n, view_vec);
    var uv3 = animate_uv(base_uv3, vfx.layer3_pan, vfx.layer3_rot, vfx.layer3_tile.xy, t);
#ifdef AVFX_DISTORTION
    uv3 += dist * vfx.layer3_tint_dist.w;
#endif
    let s3 = tex_sample(layer3_texture, layer3_sampler, uv3);
    let rgb3_raw = mix(s3.rgb * vfx.layer3_tint_dist.rgb, vfx.layer3_tint_dist.rgb, vfx.flags3.x);
    let a3_raw = mix(s3.a, 1.0, vfx.flags3.z);
    let l3 = apply_hsla(rgb3_raw, a3_raw, vfx.layer3_hsla, vfx.flags3.y);
    acc = blend_layer(acc, l3, vfx.layer_blend_modes.z, vfx.layer_blend_modes.w);
#endif

    if acc.a < vfx.bloom.w {
        discard;
    }

    var base_rgb = acc.rgb;
#ifdef AVFX_HUE
    base_rgb = eval_particle_hue(base_rgb, vfx.hue0, vfx.hue1, vfx.hue2, vfx.hue3);
#endif

    // The game uses only the red, green and blue of the flat colour. A placed
    // light cone can carry an alpha of 6, which does nothing. The base colour is
    // the effect's own tint and fade, stored as linear light.
    var colour = base_rgb * vfx.flat_colour.rgb * to_display(material.base_color.rgb);
#ifdef VERTEX_COLORS
    colour = colour * in.color.rgb;
#endif
    var alpha = acc.a;

#ifdef AVFX_FRESNEL
    var fresnel_v = normalize(view_vec);
#ifdef AVFX_DISTORTION
    if vfx.flags3.w > 0.5 {
        fresnel_v = fresnel_v + vfx.fresnel_params.w * dist_normal;
    }
#endif
    let raw_span = vfx.fresnel_params.z - vfx.fresnel_params.x;
    let span = select(min(raw_span, -1e-4), max(raw_span, 1e-4), raw_span >= 0.0);
    let f_term = clamp((1.0 + vfx.fresnel_params.x - abs(dot(n, fresnel_v))) / span, 0.0, 1.0);
    let f = pow(f_term, max(vfx.fresnel_params.y, 1e-4));
    let fresnel_tint = mix(vfx.fresnel_hue0, vfx.fresnel_hue1, f);
    let blended = blend_layer(vec4<f32>(colour, alpha), fresnel_tint, vfx.fresnel_blend_modes.x, vfx.fresnel_blend_modes.y);
    colour = blended.rgb;
    alpha = blended.a;
#endif

    alpha = clamp(min(alpha, vfx.bloom.z) * material.base_color.a, 0.0, 1.0);
#ifdef VERTEX_COLORS
    alpha = clamp(alpha * in.color.a, 0.0, 1.0);
#endif
    // The game's shader for these effects reads no scene depth, so an effect does
    // not fade where it meets a wall.
#ifdef AVFX_OPAQUE
    let fogs = vfx.has_room_ramp * vfx.fog_opaque > 0.5;
#else
    let fogs = vfx.has_room_ramp > 0.5;
#endif
    if fogs {
        // The effect's fog has no sky part. The game sets the fog's colour to black
        // while it draws an additive effect, so fog dims the effect and never adds
        // light to its dark parts.
        colour = max(colour, vec3<f32>(0.0));
        let fogged = swtor_apply_fog_no_sky(colour, in.world_position.xyz, room_ramp);
#ifdef AVFX_ADDITIVE
        colour = colour * (1.0 - fogged.w);
#else
#ifdef AVFX_ALPHA_BLEND
        colour = fogged.rgb;
#else
#ifdef AVFX_OPAQUE
        colour = fogged.rgb;
#else
        colour = select(colour * (1.0 - fogged.w), fogged.rgb, vfx.flags1.w > 0.5);
#endif
#endif
#endif
    }

    var out: FragmentOutput;
#ifdef AVFX_ADDITIVE
    out.color = vec4<f32>(added_light(see_through_colour(colour, vfx.bloom.xy), alpha), 0.0);
#else
#ifdef AVFX_ALPHA_BLEND
    out.color = vec4<f32>(to_linear(see_through_colour(colour, vfx.bloom.xy)), alpha);
#else
#ifdef AVFX_OPAQUE
    // A solid effect draws its plain colour. Its alpha says how much it blooms.
#ifdef AVFX_COVERAGE_ALPHA
    out.color = vec4<f32>(to_linear(colour), alpha);
#else
    out.color = vec4<f32>(to_linear(colour), alpha * clamp(vfx.bloom.y, 0.0, 1.0));
#endif
#else
    let seen = see_through_colour(colour, vfx.bloom.xy);
    if vfx.flags1.w > 0.5 {
        out.color = vec4<f32>(to_linear(seen), alpha);
    } else {
        out.color = vec4<f32>(added_light(seen, alpha), 0.0);
    }
#endif
#endif
#endif
    return out;
}
