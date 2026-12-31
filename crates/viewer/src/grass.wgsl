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
//
// With Bending Grass on, the upper corners also lean away from the characters
// near the blade (`blade_bend`). The game's own grass does not do this.
//
// With Cuttable Grass on, a lightsaber cuts blades off at the height it passed
// at and with the tilt of its swing (`blade_cut`). The pixels above the cut are
// left out (`cut_away`). The game's own grass does not do this either. The clippings that fly off are cards too, whose
// batch is `LOOSE`. They stay where the viewer puts them.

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
// What bends the grass (`grass::bend_texels`). Both passes read it, because
// both work out the position. The first texel holds how many bends there are
// and the circle on the ground around them all: its centre and its radius.
// Each bend then has two texels. The first holds the character's feet and how
// far the bend reaches. The second holds the end of the path behind the
// character, and how strong the bend is.
@group(#{MATERIAL_BIND_GROUP}) @binding(9)
var bends: texture_2d<f32>;
// Where the grass is cut (`grass::cut_texel`), for square cells on the ground.
// The first number is the height of the cut in the world at the cell's middle,
// in centimetres. The second is when it was cut, in sixteenths of a second and
// one more, or 0 for a cell that is not cut. Both start over at the end of their
// range, and the map repeats over the ground. The last two say how far the cut
// rises along x and z, in thousandths and with a sign.
@group(#{MATERIAL_BIND_GROUP}) @binding(10)
var cuts: texture_2d<u32>;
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

// How far a blade leans at most, in radians.
const BEND_LEAN: f32 = 0.9;
// Which part of its height a blade loses under a character's feet.
const BEND_PRESS: f32 = 0.25;
// How far a blade's foot may be above or below the character's feet, in
// metres. The bend is whole up to the first number and gone at the second.
const BEND_RISE: vec2<f32> = vec2<f32>(0.6, 1.6);

// How far the characters nearby move the upper corners of a blade that stands
// `height` metres tall. Nothing at all while the list is empty.
//
// The bend depends on the blade's foot and not on the corner, so both upper
// corners move alike and the card keeps its width.
fn blade_bend(foot: vec3<f32>, height: f32) -> vec3<f32> {
    let around = textureLoad(bends, vec2<i32>(0, 0), 0);
    let count = i32(around.x);
    let to_foot = foot.xz - around.yz;
    if count <= 0 || dot(to_foot, to_foot) >= around.w * around.w {
        return vec3<f32>(0.0);
    }
    var lean = vec2<f32>(0.0);
    var total = 0.0;
    var pressed = 0.0;
    for (var i = 0; i < count; i++) {
        let feet = textureLoad(bends, vec2<i32>(1 + 2 * i, 0), 0);
        let trail = textureLoad(bends, vec2<i32>(2 + 2 * i, 0), 0);
        let path = trail.xyz - feet.xyz;
        let path_sq = dot(path.xz, path.xz);
        // The nearest place on the path, from 0 at the feet to 1 at its end.
        let along = clamp(dot(foot.xz - feet.xz, path.xz) / max(path_sq, 0.000001), 0.0, 1.0);
        let away = (foot.xz - feet.xz - path.xz * along) / feet.w;
        let gap = length(away);
        if gap >= 1.0 {
            continue;
        }
        let rise = abs(foot.y - feet.y - path.y * along);
        // The bend fades along the path. A character that stands still has no
        // path, and bends the grass alike on every side.
        let behind = along * smoothstep(0.0, feet.w, sqrt(path_sq));
        let weight = trail.w
            * (1.0 - behind)
            * (1.0 - smoothstep(0.0, 1.0, gap))
            * (1.0 - smoothstep(BEND_RISE.x, BEND_RISE.y, rise));
        // `away` is nothing right under the character, so a blade there is
        // pressed down but leans nowhere, and never flips from one side to the
        // other. The lean is greatest at about 0.4 of the reach, where the
        // factor brings it to 1.
        let share = weight * weight;
        lean += away * (3.85 * weight * share);
        total += share;
        pressed = max(pressed, weight);
    }
    // The strong bends count most in the mean, and one that starts or ends at
    // nothing changes nothing.
    lean /= max(total, 0.000001);
    let amount = length(lean);
    let angle = min(amount, 1.0) * BEND_LEAN;
    let side = lean * (sin(angle) / max(amount, 0.0001));
    let stands = cos(angle) * (1.0 - BEND_PRESS * pressed);
    return vec3<f32>(side.x, stands - 1.0, side.y) * height;
}

// How many cells the map of cuts has on a side, and how wide one is in metres.
const CUT_SIDE: i32 = 512;
const CUT_CELL: f32 = 0.2;
// How far from the camera a cut shows along each axis, in metres. The map
// repeats farther out, so this is less than half its width.
const CUT_RANGE: f32 = 48.0;
// The least that is left of a blade, in metres.
const CUT_LOWEST: f32 = 0.1;
// A lightsaber that passed farther below a blade's foot than this was under the
// ground there and cut nothing, in metres.
const CUT_DEEP: f32 = 1.0;
// Cut grass stays short for the first number of seconds, and all of it grows
// back over the second. By then it has grown by `CUT_GROWS` metres.
const CUT_STAYS_SECS: f32 = 45.0;
const CUT_GROWS_SECS: f32 = 20.0;
const CUT_GROWS: f32 = 2.5;
// Each card starts to grow up to this many seconds late, and the quickest one
// takes this many seconds.
const CUT_LATE_SECS: f32 = 6.0;
const CUT_QUICK_SECS: f32 = 10.0;
// How far a card's cut may lie above or below the swing's, in metres, and how
// much its tilt may differ.
const CUT_UNEVEN: f32 = 0.05;
const CUT_UNEVEN_TILT: f32 = 0.12;
// How wide a stalk of a cut card is, and how far its end may lie above or below
// the cut, both in metres.
const CUT_STALK: f32 = 0.022;
const CUT_RAGGED: f32 = 0.03;
// The height of the cut of a blade that is whole.
const WHOLE: f32 = 1000.0;
// The batch of a clipping.
const LOOSE: u32 = 5u;

// Four numbers from 0 to 1 that are always the same for the same `seed`.
fn cut_rolls(seed: vec2<u32>) -> vec4<f32> {
    var h = (seed.x * 1597334677u) ^ (seed.y * 3812015801u);
    h = (h ^ (h >> 15u)) * 2246822519u;
    h = (h ^ (h >> 13u)) * 3266489917u;
    h = h ^ (h >> 16u);
    return vec4<f32>(
        f32(h & 0xffu), f32((h >> 8u) & 0xffu), f32((h >> 16u) & 0xffu), f32(h >> 24u),
    ) / 255.0;
}

// How high above its foot a blade is cut off at a corner, `aside` metres from
// the foot along `right`. The cut is a plane in the world, so the edge runs on
// from card to card and keeps its tilt while the camera moves around it.
fn blade_cut(foot: vec3<f32>, right: vec2<f32>, aside: f32) -> f32 {
    let away = abs(foot.xz - view.world_position.xz);
    if max(away.x, away.y) > CUT_RANGE {
        return WHOLE;
    }
    let place = floor(foot.xz / CUT_CELL);
    let cell = vec2<i32>(place) & vec2<i32>(CUT_SIDE - 1);
    let cut = textureLoad(cuts, cell, 0);
    if cut.y == 0u {
        return WHOLE;
    }
    var age = globals.time - f32(cut.y - 1u) / 16.0;
    // The clock starts over every hour.
    if age < -1.0 {
        age += 3600.0;
    }
    if age >= CUT_STAYS_SECS + CUT_GROWS_SECS {
        return WHOLE;
    }
    var above = (i32(cut.x) - i32(floor(foot.y * 100.0))) & 0xffff;
    if above >= 0x8000 {
        above -= 0x10000;
    }
    let height = f32(above) * 0.01;
    if height < -CUT_DEEP {
        return WHOLE;
    }
    // Every corner of a card has the same foot, and so the same numbers.
    let rolls = cut_rolls(bitcast<vec2<u32>>(foot.xz));
    let uneven = rolls * 2.0 - 1.0;
    let tilt = vec2<f32>(bitcast<vec2<i32>>(cut.zw << vec2<u32>(16u)) >> vec2<u32>(16u)) * 0.001;
    let middle = (place + 0.5) * CUT_CELL;
    let rise = dot(tilt, foot.xz - middle)
        + (dot(tilt, right) + uneven.y * CUT_UNEVEN_TILT) * aside
        + uneven.x * CUT_UNEVEN;
    let starts = CUT_STAYS_SECS + rolls.z * CUT_LATE_SECS;
    let takes = mix(CUT_QUICK_SECS, CUT_GROWS_SECS - CUT_LATE_SECS, rolls.w);
    let grown = clamp((age - starts) / takes, 0.0, 1.0);
    return height + rise + grown * grown * CUT_GROWS;
}

// Whether a lightsaber cut this pixel off. `cut` is `BladePosition::cut`. The
// stalks of a card end at slightly different heights.
fn cut_away(cut: vec3<f32>) -> bool {
    let edge = max(cut.z, CUT_LOWEST);
    if cut.y <= edge - CUT_RAGGED {
        return false;
    }
    let stalk = bitcast<u32>(i32(floor(cut.x / CUT_STALK)));
    return cut.y > edge + (cut_rolls(vec2<u32>(stalk, 1u)).x * 2.0 - 1.0) * CUT_RAGGED;
}

struct BladePosition {
    world: vec3<f32>,
    clip: vec4<f32>,
    // Where the corner is along the card, how high above its foot, and how high
    // the card is cut there, in metres. The first number starts at another place
    // for each card, so that no two have the same ragged edge.
    cut: vec3<f32>,
}

fn blade_position(vertex: Vertex) -> BladePosition {
    var out: BladePosition;

    let to_camera = view.world_position.xz - vertex.foot.xz;
    let far = length(to_camera);
    let batch = u32(vertex.tint.a * 255.0 + 0.5);
    let loose = batch >= LOOSE;
    var sink = grass.last_batch.xy;
    if batch < 4u {
        sink = vec2<f32>(grass.sink_start[batch], grass.sink_end[batch]);
    }
    var stands = 1.0 - clamp((far - sink.x) / (sink.y - sink.x), 0.0, 1.0);
    if loose {
        stands = 1.0;
    }

    let facing = select(vec2<f32>(0.0, 1.0), to_camera / max(far, 0.001), far > 0.001);
    let right = vec2<f32>(facing.y, -facing.x);
    let corner = vec3<f32>(
        vertex.foot.x + right.x * vertex.corner.x,
        vertex.foot.y + vertex.corner.y * stands,
        vertex.foot.z + right.y * vertex.corner.x,
    );

    out.cut = vec3<f32>(0.0, 0.0, WHOLE);
    if !loose {
        out.cut = vec3<f32>(
            vertex.corner.x + fract(vertex.foot.x + vertex.foot.z) * 64.0,
            vertex.corner.y * stands,
            blade_cut(vertex.foot, right, vertex.corner.x),
        );
    }

    // Only the upper corners sway.
    let p1 = grass.wind1;
    let p2 = grass.wind2;
    let game = corner * 0.1;
    let s = (game.x + game.y + game.z) * p1.w;
    let t = globals.time * p1.z;
    let weight = select(0.0, stands, vertex.corner.y > 0.0 && !loose) * p1.y;
    let wind = vec3<f32>(
        sin(s + t),
        sin(t - s - 0.5) + sin(s + 0.5 + 1.73 * t),
        sin(1.73 * t - s),
    ) * weight * vec3<f32>(p2.x, p2.y, p2.x);
    // The wind counts in thousandths of a game unit, which is 10 m.
    out.world = corner + wind * 0.01;
    // Only the upper corners bend, too.
    if vertex.corner.y > 0.0 && stands > 0.0 && !loose {
        out.world += blade_bend(vertex.foot, vertex.corner.y * stands);
    }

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
    // As in `BladePosition`.
    @location(3) cut: vec3<f32>,
}

@vertex
fn vertex(vertex: Vertex) -> VertexOutput {
    let blade = blade_position(vertex);
    var out: VertexOutput;
    out.position = blade.clip;
    out.uv = vertex.uv;
    out.cut = blade.cut;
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
    if cut_away(in.cut) || blade_texel(in.uv).a < grass.last_batch.z {
        discard;
    }
    var out: FragmentOutput;
#ifdef NORMAL_PREPASS
    out.normal = vec4<f32>(normalize(in.normal) * 0.5 + vec3<f32>(0.5), 1.0);
#endif
#ifdef MOTION_VECTOR_PREPASS
    // The camera's movement alone. The sway, the bend and the turn of a card
    // between two frames are left out. Both places come from where the corner
    // is now, so a blade that stays bent moves with the ground.
    let now = view.unjittered_clip_from_world * vec4<f32>(in.world_position, 1.0);
    let before = previous_view_uniforms.clip_from_world * vec4<f32>(in.world_position, 1.0);
    out.motion_vector = (now.xy / now.w - before.xy / before.w) * vec2<f32>(0.5, -0.5);
#endif
    return out;
}
#else
@fragment
fn fragment(in: VertexOutput) {
    if cut_away(in.cut) || blade_texel(in.uv).a < grass.last_batch.z {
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
    // As in `BladePosition`.
    @location(5) cut: vec3<f32>,
}

// The clouds and the fog hardly change over a card of about a metre, so they
// are worked out for its corners and not for every pixel.
@vertex
fn vertex(vertex: Vertex) -> VertexOutput {
    let blade = blade_position(vertex);
    var out: VertexOutput;
    out.position = blade.clip;
    out.uv = vertex.uv;
    out.cut = blade.cut;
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
    if cut_away(in.cut) || texel.a < grass.last_batch.z {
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
