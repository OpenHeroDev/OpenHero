// Terrain grass (SWTOR's `Grass` shader): cards that face the camera.
//
// The depth prepass and the main pass both use this file. The prepass tests
// the texture's alpha and writes the depth. The main pass then lights only the
// pixels whose depth equals that one (`GRASS_DEPTH_DRAWN`). Both passes
// therefore have to get the very same position for a corner, so
// `blade_position` is the only place that works it out.
//
// A card turns around its foot to face the camera and never tilts. It sways in
// the wind as a plant does (see `vegetation_vertex.wgsl`), with its lower
// corners held still. It sinks into the ground as the camera gets as far away
// as its batch reaches: its height goes to nothing and its width stays.

#import bevy_pbr::{
    mesh_view_bindings::view,
    view_transformations::position_world_to_clip,
}
#ifdef PREPASS_PIPELINE
struct PrepassGlobals {
    time: f32,
    delta_time: f32,
    frame_count: u32,
#ifdef SIXTEEN_BYTE_ALIGNMENT
    _webgl2_padding: f32,
#endif
}
@group(0) @binding(1) var<uniform> globals: PrepassGlobals;
#ifdef MOTION_VECTOR_PREPASS
#import bevy_pbr::prepass_bindings::previous_view_uniforms
#endif
#else
#import bevy_pbr::{
    mesh_view_bindings::globals,
    pbr_functions::main_pass_post_lighting_processing,
    pbr_types::PbrInput,
}
#import viewer::swtor_lighting::{
    SWTOR_MIN_RETURN_COLOR,
    swtor_eval_fog_no_sky,
    swtor_linear_to_srgb,
    swtor_srgb_to_linear,
    swtor_world_sun_mask,
}
#import viewer::swtor_foliage_lighting::swtor_grass_lighting
#endif

struct GrassUniform {
    // Where the blades of the first four batches start to sink, in metres.
    sink_start: vec4<f32>,
    // Where the blades of the first four batches are gone.
    sink_end: vec4<f32>,
    // Where the fifth batch starts to sink and is gone, the least alpha that
    // is drawn, and how much light shines through (`vegetationParams2.z`).
    last_batch: vec4<f32>,
    // The numbers of the sway, in the places a plant's `vegetationParams1` and
    // `vegetationParams2` have them. They are not the material's own.
    wind1: vec4<f32>,
    wind2: vec4<f32>,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(0)
var<uniform> grass: GrassUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(1)
var diffuse_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(2)
var diffuse_sampler: sampler;
#ifndef PREPASS_PIPELINE
@group(#{MATERIAL_BIND_GROUP}) @binding(3)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(4)
var ramp_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(5)
var room_lighting: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(6)
var cloud_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(7)
var cloud_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(8)
var cloud_mask_texture: texture_2d<f32>;
#endif

struct Vertex {
    // The blade's foot, in world space.
    @location(0) foot: vec3<f32>,
    // How far the corner lies to the side of the foot, and how high above it.
    @location(1) corner: vec2<f32>,
    @location(2) uv: vec2<f32>,
    // The ground's normal under the blade.
    @location(3) ground: vec4<f32>,
    // The blade's colour in display space, and the number of its batch as a
    // byte in the alpha.
    @location(4) tint: vec4<f32>,
}

struct BladePosition {
    world: vec3<f32>,
    clip: vec4<f32>,
}

fn blade_position(vertex: Vertex) -> BladePosition {
    var out: BladePosition;

    let to_camera = view.world_position.xz - vertex.foot.xz;
    let far = length(to_camera);
    let batch = u32(vertex.tint.a * 255.0 + 0.5);
    var sink = grass.last_batch.xy;
    if batch < 4u {
        sink = vec2<f32>(grass.sink_start[batch], grass.sink_end[batch]);
    }
    let stands = 1.0 - clamp((far - sink.x) / (sink.y - sink.x), 0.0, 1.0);

    let facing = select(vec2<f32>(0.0, 1.0), to_camera / max(far, 0.001), far > 0.001);
    let right = vec2<f32>(facing.y, -facing.x);
    let corner = vec3<f32>(
        vertex.foot.x + right.x * vertex.corner.x,
        vertex.foot.y + vertex.corner.y * stands,
        vertex.foot.z + right.y * vertex.corner.x,
    );

    // Only the upper corners sway.
    let p1 = grass.wind1;
    let p2 = grass.wind2;
    let game = corner * 0.1;
    let s = (game.x + game.y + game.z) * p1.w;
    let t = globals.time * p1.z;
    let weight = select(0.0, stands, vertex.corner.y > 0.0) * p1.y;
    let wind = vec3<f32>(
        sin(s + t),
        sin(t - s - 0.5) + sin(s + 0.5 + 1.73 * t),
        sin(1.73 * t - s),
    ) * weight * vec3<f32>(p2.x, p2.y, p2.x);
    // The wind counts in thousandths of a game unit, which is 10 m.
    out.world = corner + wind * 0.01;

    if stands <= 0.0 {
        // A blade that is gone puts all its corners on one point outside the
        // view, so nothing of it is drawn.
        out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    } else {
        out.clip = position_world_to_clip(out.world);
    }
    return out;
}

// The texture where the blade is drawn at this pixel.
fn blade_texel(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleBias(diffuse_texture, diffuse_sampler, uv, view.mip_bias);
}

#ifdef PREPASS_PIPELINE

struct VertexOutput {
    @builtin(position) @invariant position: vec4<f32>,
    @location(0) uv: vec2<f32>,
#ifdef NORMAL_PREPASS
    @location(1) normal: vec3<f32>,
#endif
#ifdef MOTION_VECTOR_PREPASS
    @location(2) world_position: vec3<f32>,
#endif
}

@vertex
fn vertex(vertex: Vertex) -> VertexOutput {
    let blade = blade_position(vertex);
    var out: VertexOutput;
    out.position = blade.clip;
    out.uv = vertex.uv;
#ifdef NORMAL_PREPASS
    out.normal = vertex.ground.xyz;
#endif
#ifdef MOTION_VECTOR_PREPASS
    out.world_position = blade.world;
#endif
    return out;
}

#ifdef PREPASS_FRAGMENT
struct FragmentOutput {
#ifdef NORMAL_PREPASS
    @location(0) normal: vec4<f32>,
#endif
#ifdef MOTION_VECTOR_PREPASS
    @location(1) motion_vector: vec2<f32>,
#endif
}

@fragment
fn fragment(in: VertexOutput) -> FragmentOutput {
    if blade_texel(in.uv).a < grass.last_batch.z {
        discard;
    }
    var out: FragmentOutput;
#ifdef NORMAL_PREPASS
    out.normal = vec4<f32>(normalize(in.normal) * 0.5 + vec3<f32>(0.5), 1.0);
#endif
#ifdef MOTION_VECTOR_PREPASS
    // The camera's movement alone. The sway and the turn of a card between two
    // frames are left out.
    let now = view.unjittered_clip_from_world * vec4<f32>(in.world_position, 1.0);
    let before = previous_view_uniforms.clip_from_world * vec4<f32>(in.world_position, 1.0);
    out.motion_vector = (now.xy / now.w - before.xy / before.w) * vec2<f32>(0.5, -0.5);
#endif
    return out;
}
#else
@fragment
fn fragment(in: VertexOutput) {
    if blade_texel(in.uv).a < grass.last_batch.z {
        discard;
    }
}
#endif

#else

struct VertexOutput {
    @builtin(position) @invariant position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    // The ground's normal. The wind does not change it.
    @location(1) normal: vec3<f32>,
    // The world position, and the depth in view space.
    @location(2) world_position: vec4<f32>,
    // The blade's colour, and how much sun the clouds let through.
    @location(3) tint: vec4<f32>,
    // The fog's colour, and how much of it covers the blade.
    @location(4) fog: vec4<f32>,
}

// The clouds and the fog hardly change over a card of about a metre, so they
// are worked out for its corners and not for every pixel.
@vertex
fn vertex(vertex: Vertex) -> VertexOutput {
    let blade = blade_position(vertex);
    var out: VertexOutput;
    out.position = blade.clip;
    out.uv = vertex.uv;
    out.normal = vertex.ground.xyz;
    let view_z = dot(vec4<f32>(
        view.view_from_world[0].z,
        view.view_from_world[1].z,
        view.view_from_world[2].z,
        view.view_from_world[3].z,
    ), vec4<f32>(blade.world, 1.0));
    out.world_position = vec4<f32>(blade.world, view_z);
    let sun = swtor_world_sun_mask(
        room_lighting, blade.world, cloud_texture, cloud_sampler, cloud_mask_texture,
    );
    out.tint = vec4<f32>(vertex.tint.rgb, sun);
    out.fog = vec4<f32>(0.0);
    let t6 = textureLoad(ramp_texture, vec2<i32>(6, 3), 0);
    // Below one half the room has no fog. Grass takes the fog without the
    // colour of the sky, as in the game.
    if t6.y >= 0.5 {
        out.fog = swtor_eval_fog_no_sky(
            blade.world,
            textureLoad(ramp_texture, vec2<i32>(2, 3), 0),
            textureLoad(ramp_texture, vec2<i32>(3, 3), 0),
            textureLoad(ramp_texture, vec2<i32>(4, 3), 0),
            textureLoad(ramp_texture, vec2<i32>(5, 3), 0),
            t6,
        );
    }
    return out;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let texel = blade_texel(in.uv);
#ifndef GRASS_DEPTH_DRAWN
    if texel.a < grass.last_batch.z {
        discard;
    }
#endif
    var lit = vec3<f32>(0.0);
    if in.fog.a < 0.999 {
        lit = swtor_grass_lighting(
            in.world_position.xyz,
            in.normal,
            in.world_position.w,
            swtor_linear_to_srgb(texel.rgb),
            in.tint.rgb,
            in.uv.y,
            grass.last_batch.w,
            in.tint.a,
            ramp_texture,
            ramp_sampler,
        );
    }
    let fogged = mix(lit, in.fog.rgb, in.fog.a);
    let shown = clamp(fogged + SWTOR_MIN_RETURN_COLOR, vec3<f32>(0.0), vec3<f32>(1.0));

    var pbr_input: PbrInput;
    pbr_input.world_position = vec4<f32>(in.world_position.xyz, 1.0);
    pbr_input.frag_coord = in.position;
    // The alpha is how much the pixel blooms, and the game's grass never blooms.
    return main_pass_post_lighting_processing(
        pbr_input, vec4<f32>(swtor_srgb_to_linear(shown), 0.0),
    );
}

#endif
