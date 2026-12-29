// SWTOR's layered `AnimatedUV` effects (light fogs, god rays, starry skies).
// The layers combine from the material's parameters, matched against how
// the effects look in game:
//
//   c      = diffuse(uv0) * animTexTint0
//   c.rgb  = c.rgb * diffuseFlatColorProp + (layer1(uv1).rgb - 0.5) * animTexTint1 * 0.5
//   c.rgb  = lerp(c.rgb, animTexTint2.rgb * layer2(uv2).rgb, layer2.a * animTexTint2.a)
//   hue    = lerp(animFresnelHue0, animFresnelHue1, fresnel((N.V)^2).r)
//   colour = c.rgb * hue.rgb, alpha = c.a * hue.a
//   screen += colour * bloomMaterialParams.x, bloom += colour * bloomMaterialParams.y
//
// The blend works in gamma space on the values as stored (layer 1 is centred
// on a mid grey, the colours are used as written), and the result turns
// linear at the end. `bloomMaterialParams` splits the colour between the
// frame and the bloom: a light's fog (`0, 2`) shows only as bloom. Here both go to the frame, the bloom share weighted by
// BLOOM_SHARE; the camera's bloom and depth of field soften it.
//
// Each texture also turns around a pivot. A copy runs on the clock plus its own
// offset, unless the material asks for one clock. A texel under the alpha test's
// level is cut away. The colour fades to the room's fog before the weights.

#import bevy_pbr::{
    forward_io::FragmentOutput,
    pbr_functions::calculate_view,
    mesh_view_bindings::{globals, view},
    mesh_functions,
    view_transformations::position_world_to_clip,
}
#ifdef BINDLESS
#import bevy_pbr::{
    mesh_bindings::mesh,
    pbr_bindings::{material_indices, material_array},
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
#import viewer::swtor_tex::tex_sample
#import viewer::swtor_lighting::swtor_apply_fog_no_sky

struct Vertex {
    @builtin(instance_index) instance_index: u32,
    @location(0) position: vec3<f32>,
#ifdef AUV_NORMAL
    @location(1) normal: vec3<f32>,
#endif
#ifdef AUV_UV0
    @location(2) uv0: vec2<f32>,
#endif
#ifdef AUV_UV1
    @location(3) uv1: vec2<f32>,
#endif
#ifdef AUV_UV2
    @location(4) uv2: vec2<f32>,
#endif
}

struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv0: vec2<f32>,
    @location(3) uv1: vec2<f32>,
    @location(4) uv2: vec2<f32>,
#ifdef BINDLESS
    @location(5) @interpolate(flat) instance_index: u32,
#endif
    @location(6) @interpolate(flat) clock_offset: f32,
}

// Each layer tiles on its own UV set, as the models are made: the diffuse
// on the first, layer 1 on the second, layer 2 on the third. A set the mesh
// lacks is the first.
@vertex
fn vertex(v: Vertex) -> Varyings {
    var out: Varyings;
    let world_from_local = mesh_functions::get_world_from_local(v.instance_index);
    out.world_position = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(v.position, 1.0));
    out.position = position_world_to_clip(out.world_position.xyz);
    out.world_normal = vec3<f32>(0.0, 1.0, 0.0);
#ifdef AUV_NORMAL
    out.world_normal = mesh_functions::mesh_normal_local_to_world(v.normal, v.instance_index);
#endif
    out.uv0 = vec2<f32>(0.5, 0.5);
#ifdef AUV_UV0
    out.uv0 = v.uv0;
#endif
    out.uv1 = out.uv0;
    out.uv2 = out.uv0;
#ifdef AUV_UV1
    out.uv1 = v.uv1;
#endif
#ifdef AUV_UV2
    out.uv2 = v.uv2;
#endif
#ifdef BINDLESS
    out.instance_index = v.instance_index;
#endif
    out.clock_offset = bitcast<f32>(mesh_functions::get_tag(v.instance_index));
    return out;
}

struct AnimatedUvUniform {
    tint0: vec4<f32>,
    tint1: vec4<f32>,
    tint2: vec4<f32>,
    hue0: vec4<f32>,
    hue1: vec4<f32>,
    flat_colour: vec4<f32>,
    scroll01: vec4<f32>,
    scroll2: vec4<f32>,
    bloom: vec4<f32>,
    flags: vec4<f32>,
    particle_hue0: vec4<f32>,
    particle_hue1: vec4<f32>,
    particle_hue2: vec4<f32>,
    // xyz = turn of each texture in radians a second, w = one clock for all
    rotation: vec4<f32>,
    pivot01: vec4<f32>,
    // xy = pivot of layer 2, z = alpha test level, w = highest opacity
    pivot2: vec4<f32>,
}

#ifdef BINDLESS
struct AnimatedUvIndices {
    material: u32,
    layer1_texture: u32,
    layer1_sampler: u32,
    layer2_texture: u32,
    layer2_sampler: u32,
    fresnel_texture: u32,
    fresnel_sampler: u32,
    room_ramp: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(108)
var<storage> auv_indices: array<AnimatedUvIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(109)
var<storage> auv_materials: array<AnimatedUvUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> layers_uniform: AnimatedUvUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var layer1_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var layer1_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var layer2_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var layer2_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var fresnel_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
var fresnel_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(107)
var room_ramp: texture_2d<f32>;
#endif

const TAU: f32 = 6.28318530718;

// Turns a texture around its pivot, then scrolls it.
fn moved_uv(uv: vec2<f32>, pivot: vec2<f32>, turn: f32, scroll: vec2<f32>, t: f32) -> vec2<f32> {
    let angle = (fract(t * turn / TAU + 0.5) - 0.5) * TAU;
    let c = cos(angle);
    let s = sin(angle);
    let d = uv - pivot;
    return vec2<f32>(c * d.x - s * d.y, s * d.x + c * d.y) + pivot + fract(scroll * t);
}

// How much the colour is weighted by its alpha when added.
const ALPHA_WEIGHT: f32 = 1.0;

// How much of the bloom share lands on the frame. Measured against
// the game: with 10, the Allegiance page's blue smoke has the brightness of
// a screenshot of SWTOR's, blue channel in linear light within about 20%
// over three patches (ratios 1.12, 1.04, 0.79).
const BLOOM_SHARE: f32 = 10.0;

fn eval_particle_hue(rgb: vec3<f32>, layers: AnimatedUvUniform) -> vec3<f32> {
    let lum = rgb.r * 0.33 + rgb.g * 0.34 + rgb.b * 0.33;
    let span0 = max(layers.particle_hue1.w - layers.particle_hue0.w, 0.0001);
    let span1 = max(layers.particle_hue2.w - layers.particle_hue1.w, 0.0001);
    let t0 = clamp((lum - layers.particle_hue0.w) / span0, 0.0, 1.0);
    let t1 = clamp((lum - layers.particle_hue1.w) / span1, 0.0, 1.0);
    let c01 = mix(layers.particle_hue0.rgb, layers.particle_hue1.rgb, t0);
    return mix(c01, layers.particle_hue2.rgb, t1);
}

@fragment
fn fragment(
    in: Varyings,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
#ifdef BINDLESS
    let slot = mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let pbr_bound = material_indices[slot];
    let material = material_array[pbr_bound.material];
    let base_color_texture = pbr_bound.base_color_texture;
    let base_color_sampler = pbr_bound.base_color_sampler;
    let bound = auv_indices[slot];
    let layers = auv_materials[bound.material];
    let layer1_texture = bound.layer1_texture;
    let layer1_sampler = bound.layer1_sampler;
    let layer2_texture = bound.layer2_texture;
    let layer2_sampler = bound.layer2_sampler;
    let fresnel_texture = bound.fresnel_texture;
    let fresnel_sampler = bound.fresnel_sampler;
    let room_ramp = bound.room_ramp;
#else
    let layers = layers_uniform;
#endif
    let t = globals.time + select(in.clock_offset, 0.0, layers.rotation.w > 0.5);
    // The diffuse map is an sRGB image, decoded as it is sampled: back to
    // the stored values. Layer 1, layer 2, and fresnel upload linearly.
    let d = tex_sample(base_color_texture, base_color_sampler, moved_uv(in.uv0, layers.pivot01.xy, layers.rotation.x, layers.scroll01.xy, t));

    var d_rgb = pow(max(d.rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    if layers.flags.y > 0.5 {
        d_rgb = eval_particle_hue(d_rgb, layers);
    }
    let c = vec4<f32>(d_rgb, d.a) * layers.tint0;
    var rgb = c.rgb * layers.flat_colour.rgb * material.base_color.rgb;
    if abs(layers.tint1.x) > 0.0001 {
        let one = tex_sample(layer1_texture, layer1_sampler, moved_uv(in.uv1, layers.pivot01.zw, layers.rotation.y, layers.scroll01.zw, t));
        rgb = rgb + (one.rgb - 0.5) * layers.tint1.x * 0.5;
    }
    var layer2_a = 1.0;
    if layers.flags.z > 0.5 {
        let two = tex_sample(layer2_texture, layer2_sampler, moved_uv(in.uv2, layers.pivot2.xy, layers.rotation.z, layers.scroll2.xy, t));
        if layers.flags.x > 0.5 {
            let l2 = two * layers.tint2;
            rgb = rgb * l2.rgb;
            layer2_a = l2.a;
        } else {
            rgb = mix(rgb, layers.tint2.rgb * two.rgb, two.a * layers.tint2.a);
        }
    }

    var ramp = 0.0;
    if layers.scroll2.z > 0.001 {
        let is_ortho = view.clip_from_view[3].w == 1.0;
        let v = calculate_view(in.world_position, is_ortho);
        let facing = dot(normalize(in.world_normal), v);
        ramp = tex_sample(fresnel_texture, fresnel_sampler, vec2<f32>(facing * facing, 0.5)).r
            * layers.scroll2.z;
    }
    let hue = mix(layers.hue0, layers.hue1, ramp);

    // Cut only here, because the samples above need their neighbours.
    if c.a < layers.pivot2.z {
        discard;
    }

    var colour = max(rgb * hue.rgb, vec3<f32>(0.0));
    if layers.flags.w > 0.5 {
        // The effect's fog has no sky part. The game sets the fog's colour to black
        // while it draws an additive effect, so fog dims the effect and never adds
        // light to its dark parts.
        let fogged = swtor_apply_fog_no_sky(colour, in.world_position.xyz, room_ramp);
#ifdef AUV_ADDITIVE
        colour = colour * (1.0 - fogged.w);
#else
#ifdef AUV_ALPHA_BLEND
        colour = fogged.rgb;
#else
#ifdef AUV_OPAQUE
        colour = fogged.rgb;
#else
        colour = select(colour * (1.0 - fogged.w), fogged.rgb, layers.flags.x > 0.5);
#endif
#endif
#endif
    }
    var alpha = min(c.a * hue.a * layer2_a, layers.pivot2.w);
    alpha = clamp(alpha * layers.flat_colour.a * material.base_color.a, 0.0, 1.0);
#ifdef DEPTH_PREPASS
#ifndef PREPASS_PIPELINE
#ifndef AUV_OPAQUE
    let scene_ndc = prepass_depth(in.position, 0u);
    if scene_ndc > 0.00001 {
        let scene_z = depth_ndc_to_view_z(scene_ndc);
        let frag_z = depth_ndc_to_view_z(in.position.z);
        alpha = alpha * clamp((frag_z - scene_z) / 0.35, 0.0, 1.0);
    }
#endif
#endif
#endif
    let weight = layers.bloom.x + layers.bloom.y * BLOOM_SHARE;
    let linear_col = pow(colour, vec3<f32>(2.2)) * weight;

    var out: FragmentOutput;
#ifdef AUV_ALPHA_BLEND
    out.color = vec4<f32>(linear_col, alpha);
#else
#ifdef AUV_OPAQUE
    out.color = vec4<f32>(linear_col, alpha);
#else
#ifdef AUV_ADDITIVE
    out.color = vec4<f32>(linear_col * alpha, 0.0);
#else
    if layers.flags.x > 0.5 {
        out.color = vec4<f32>(linear_col, alpha);
    } else {
        out.color = vec4<f32>(linear_col * alpha, 0.0);
    }
#endif
#endif
#endif
    return out;
}
