// SWTOR `Water#firstPass` shader for OpenHero.
//
// The game's water pixel shader, fed with each body's stored numbers. The
// game works in its own units, where 1 unit is 10 metres, so every position
// and distance is divided by 10 before it is used. `docs/WATER-SPEC.md`
// describes each step.

#import bevy_pbr::{
    mesh_view_bindings as view_bindings,
    pbr_fragment::pbr_input_from_material_slot,
    utils::one_at_a_time,
}

#ifdef PREPASS_PIPELINE
#import bevy_pbr::{
    prepass_io::{VertexOutput, FragmentOutput},
    pbr_deferred_functions::deferred_output,
}
#else
#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions::main_pass_post_lighting_processing,
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
}
#import viewer::swtor_lighting::{
    SWTOR_MIN_RETURN_COLOR,
    swtor_linear_to_srgb,
    swtor_srgb_to_linear,
    swtor_sample_ramp,
    swtor_read_room_params,
    swtor_read_diffuse_tint,
    swtor_primary_dir_light_index,
    swtor_apply_fog_no_sky,
    swtor_specular_aa_max_power,
    swtor_world_sun_mask,
}
#import viewer::swtor_char_lighting::{
    SWTOR_LIGHT_FLAG_DO_SPECULAR,
    SWTOR_LIGHT_TYPE_DIRECTIONAL,
    SWTOR_LIGHT_TYPE_OMNI,
    SWTOR_SURFACE_WATER,
    swtor_cell_count,
    swtor_cell_light,
    swtor_light_cell,
    swtor_listed_light,
    swtor_listed_light_reaches,
    swtor_set_surface_room,
}
#ifdef DEPTH_PREPASS
#import bevy_pbr::{
    prepass_utils::prepass_depth,
    view_transformations::depth_ndc_to_view_z,
}
#endif
#import viewer::swtor_tex::tex_sample
#ifdef BINDLESS
#import bevy_pbr::mesh_bindings::mesh
#import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_3d}
#endif
#endif

struct WaterMaterialUniform {
    shallow_color: vec4<f32>,
    deep_color: vec4<f32>,
    gloss_color: vec4<f32>,
    nm_turn: vec4<f32>,
    nm_velocity: vec4<f32>,
    params: vec4<f32>,
    params2: vec4<f32>,
    params3: vec4<f32>,
    alpha1: vec4<f32>,
    alpha2: vec4<f32>,
    alpha3: vec4<f32>,
    alpha4: vec4<f32>,
}

#ifdef BINDLESS
struct WaterIndices {
    material: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
    rotation_map_1: u32,
    rotation_map_1_sampler: u32,
    rotation_map_2: u32,
    rotation_map_2_sampler: u32,
    depth_map: u32,
    depth_map_sampler: u32,
    local_lights: u32,
    surface_map: u32,
    surface_map_sampler: u32,
    room_lighting: u32,
    cloud: u32,
    cloud_mask: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(115)
var<storage> water_indices: array<WaterIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(116)
var<storage> water_materials: array<WaterMaterialUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> water_ext: WaterMaterialUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var ramp_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var rotation_map_1: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var rotation_map_1_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var rotation_map_2: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
var rotation_map_2_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(107)
var depth_map: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(108)
var depth_map_sampler: sampler;
#ifndef PREPASS_PIPELINE
@group(#{MATERIAL_BIND_GROUP}) @binding(109)
var swtor_local_lights: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(110)
var surface_map: texture_3d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(111)
var surface_map_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(112)
var room_lighting: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(113)
var cloud_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(114)
var cloud_mask_texture: texture_2d<f32>;
#endif
#endif

const GAME_UNITS_PER_METRE: f32 = 0.1;

#ifndef PREPASS_PIPELINE
#ifdef DEPTH_PREPASS
// Shoreline foam. SWTOR draws no foam where its water meets something. This is
// an optional extra of OpenHero, and `params.z` is 1 where it is on. One thin,
// pale line follows the water's edge along land, objects and characters. Its
// width changes slowly along the shore, and it laps in and out a little.
//
// All lengths are in metres and are measured across the water's surface.

// The foam's colour before the room's light, as a display value.
const FOAM_COLOR: vec3<f32> = vec3<f32>(0.86, 0.87, 0.86);
// How much of what lies behind the foam it hides. The square of this is also
// the foam's bloom amount, so a higher number makes the foam glow more.
const FOAM_COVER: f32 = 0.75;
// The line's width at its thinnest and at its thickest.
const FOAM_WIDTH_MIN: f32 = 0.04;
const FOAM_WIDTH_MAX: f32 = 0.15;
// How far apart thin and thick stretches of shore lie.
const FOAM_WIDTH_LENGTH: f32 = 4.0;
// The line's outer edge moves by this share of its width, this many times a
// second.
const FOAM_LAP_SHARE: f32 = 0.2;
const FOAM_LAP_RATE: f32 = 0.1;
// Stretches of shore this far apart lap out of step.
const FOAM_LAP_LENGTH: f32 = 7.0;
// The line is never drawn thinner than this many pixels. Where it should be
// thinner, it gets fainter instead, so it does not flicker.
const FOAM_LEAST_PIXELS: f32 = 1.5;
// The widest the line may be drawn for that reason.
const FOAM_WIDEST: f32 = 0.6;
// The foam fades out between these distances from the camera.
const FOAM_FADE_START: f32 = 40.0;
const FOAM_FADE_END: f32 = 70.0;

const FOAM_TAU: f32 = 6.2831853;

// A fixed random number from 0 to 1 for each cell of the world. Whole numbers
// keep it the same everywhere in a large area.
fn water_foam_hash(cell: vec2<i32>) -> f32 {
    var h = (bitcast<u32>(cell.x) * 0x9e3779b1u) ^ (bitcast<u32>(cell.y) * 0x85ebca77u);
    h = (h ^ (h >> 15u)) * 0x2c1b3c6du;
    h = (h ^ (h >> 12u)) * 0x297a2d39u;
    h = h ^ (h >> 15u);
    return f32(h & 0xffffu) / 65535.0;
}

// Smooth noise from 0 to 1 with one bump per cell.
fn water_foam_noise(at: vec2<f32>) -> f32 {
    let base = floor(at);
    let f = at - base;
    let k = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let cell = vec2<i32>(base);
    let near = mix(water_foam_hash(cell), water_foam_hash(cell + vec2<i32>(1, 0)), k.x);
    let far = mix(
        water_foam_hash(cell + vec2<i32>(0, 1)),
        water_foam_hash(cell + vec2<i32>(1, 1)),
        k.x,
    );
    return mix(near, far, k.y);
}

// The metres of the world one pixel covers at 1 m from the camera, along the
// screen's x and y.
fn water_foam_pixel() -> vec2<f32> {
    let lens = vec2<f32>(view_bindings::view.clip_from_view[0][0], view_bindings::view.clip_from_view[1][1]);
    return 2.0 / (lens * max(view_bindings::view.main_pass_viewport.zw, vec2<f32>(1.0)));
}

// The solid point drawn `offset` pixels away from this one, seen from the
// camera, and how far in front of the camera it lies. The sky counts as very
// far away.
fn water_foam_behind(
    frag_coord: vec4<f32>,
    offset: vec2<f32>,
    ray: vec3<f32>,
    step_x: vec3<f32>,
    step_y: vec3<f32>,
) -> vec4<f32> {
    let ndc = prepass_depth(vec4<f32>(frag_coord.xy + offset, frag_coord.zw), 0u);
    let ahead = select(1e5, -depth_ndc_to_view_z(max(ndc, 0.00001)), ndc > 0.00001);
    return vec4<f32>((ray + step_x * offset.x + step_y * offset.y) * ahead, ahead);
}

// How far this point of the water is from the water's edge, in metres across
// the surface.
//
// The distance along the view would be far too long where the view skims the
// water. So the solid surface behind the water is rebuilt from the depth of
// this pixel and its neighbours, and carried on until it meets the water's
// level. The line then has the same width on a flat beach and on a wall, from
// nearly every angle. It gets thinner where the view runs almost along a beach. At the outline of a round thing the distance square to that
// surface falls to zero although the thing may be far away. A fifth of the
// plain distance, down for ground and across for walls, therefore stays the
// least it can be.
fn water_foam_distance(frag_coord: vec4<f32>, world_position: vec3<f32>, scene_ndc: f32) -> f32 {
    if scene_ndc <= 0.00001 {
        return 1000.0;
    }
    let here = -depth_ndc_to_view_z(scene_ndc);
    let from_eye = world_position - view_bindings::view.world_position;
    let ray = from_eye / max(-depth_ndc_to_view_z(frag_coord.z), 1e-4);
    let turn = view_bindings::view.view_from_world;
    let pixel = water_foam_pixel();
    let step_x = vec3<f32>(turn[0].x, turn[1].x, turn[2].x) * pixel.x;
    let step_y = vec3<f32>(turn[0].y, turn[1].y, turn[2].y) * -pixel.y;
    let mid = ray * here;

    // Of the two neighbours along each axis, the one nearer in depth is more
    // likely to lie on the same surface.
    let left = water_foam_behind(frag_coord, vec2<f32>(-1.0, 0.0), ray, step_x, step_y);
    let right = water_foam_behind(frag_coord, vec2<f32>(1.0, 0.0), ray, step_x, step_y);
    let above = water_foam_behind(frag_coord, vec2<f32>(0.0, -1.0), ray, step_x, step_y);
    let below = water_foam_behind(frag_coord, vec2<f32>(0.0, 1.0), ray, step_x, step_y);
    let dx = select(right.xyz - mid, mid - left.xyz, abs(left.w - here) < abs(right.w - here));
    let dy = select(below.xyz - mid, mid - above.xyz, abs(above.w - here) < abs(below.w - here));
    let across = cross(dx, dy);
    let normal = across / max(length(across), 1e-12);

    let behind = mid - from_eye;
    let square = abs(dot(behind, normal));
    let lean = length(normal.xz);
    let plain = length(vec2<f32>(length(behind.xz) * lean, behind.y * normal.y));
    // On level ground the edge is far away, however shallow the water is.
    return max(square, plain * 0.2) / max(lean, 0.01);
}

// How much foam covers the water here, from 0 to 1. `away` is the distance
// above and `pixel` is how much it changes over one pixel. The noise is laid
// out in the world, so the foam does not slide with the camera.
fn water_foam(away: f32, pixel: f32, at: vec2<f32>, eye_distance: f32) -> f32 {
    if away >= FOAM_WIDEST + pixel {
        return 0.0;
    }
    let thickness = water_foam_noise(at / FOAM_WIDTH_LENGTH);
    let out_of_step = water_foam_noise(at / FOAM_LAP_LENGTH + vec2<f32>(31.7, 17.3));
    let lap = sin(FOAM_TAU * (view_bindings::globals.time * FOAM_LAP_RATE + out_of_step * 2.0));
    // Squaring the noise makes thin stretches longer than thick ones.
    let width = mix(FOAM_WIDTH_MIN, FOAM_WIDTH_MAX, thickness * thickness) * (1.0 + FOAM_LAP_SHARE * lap);
    let wanted = max(width, pixel * FOAM_LEAST_PIXELS);
    let drawn = min(wanted, FOAM_WIDEST);
    // Both edges are one pixel soft: the one on the shore and the outer one.
    let soft = max(pixel, 1e-4);
    let line = clamp(away / soft + 0.5, 0.0, 1.0) * clamp((drawn - away) / soft + 0.5, 0.0, 1.0);
    return line * (width / wanted) * (1.0 - smoothstep(FOAM_FADE_START, FOAM_FADE_END, eye_distance));
}
#endif
#endif

// The game's piecewise-linear depth curve: `v0` at no depth, `v.x` at `p.x`,
// `v.y` at `p.y`, `v.z` at `p.z` and `v.w` at full depth.
fn water_knee_curve(d: f32, v0: f32, p: vec3<f32>, v: vec4<f32>) -> f32 {
    if d <= p.x {
        return v0 + d / max(p.x, 1e-6) * (v.x - v0);
    }
    if d <= p.y {
        return v.x + (d - p.x) / max(p.y - p.x, 1e-6) * (v.y - v.x);
    }
    if d <= p.z {
        return v.y + (d - p.y) / max(p.z - p.y, 1e-6) * (v.z - v.y);
    }
    return v.z + (d - p.z) / max(1.0 - p.z, 1e-6) * (v.w - v.z);
}

#ifndef PREPASS_PIPELINE
#ifdef BINDLESS
fn water_surface_sample(tex: u32, samp: u32, at: vec3<f32>) -> vec4<f32> {
    return textureSample(bindless_textures_3d[tex], bindless_samplers_filtering[samp], at);
}
#else
fn water_surface_sample(tex: texture_3d<f32>, samp: sampler, at: vec3<f32>) -> vec4<f32> {
    return textureSample(tex, samp, at);
}
#endif

fn water_quat_rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

// The room's environment map in the reflected direction, in sRGB, at the
// game's mip level `min(distance * 0.75, 2.7)`. Without an environment map
// it falls back to the lit ramp colour, brighter toward the sky.
fn water_environment(R: vec3<f32>, lod_game: f32, fallback: vec3<f32>) -> vec3<f32> {
#ifdef ENVIRONMENT_MAP
    if view_bindings::light_probes.view_cubemap_index >= 0 {
        var dir = water_quat_rotate(view_bindings::light_probes.view_rotation, R);
        dir.z = -dir.z;
#ifdef MULTIPLE_LIGHT_PROBES_IN_ARRAY
        let cube_idx = view_bindings::light_probes.view_cubemap_index;
        let max_mip = f32(max(textureNumLevels(view_bindings::specular_environment_maps[cube_idx]), 1u) - 1u);
        let env = textureSampleLevel(
            view_bindings::specular_environment_maps[cube_idx],
            view_bindings::environment_map_sampler,
            dir,
            clamp(lod_game, 0.0, max_mip),
        ).rgb;
#else
        let max_mip = f32(view_bindings::light_probes.smallest_specular_mip_level_for_view);
        let env = textureSampleLevel(
            view_bindings::specular_environment_map,
            view_bindings::environment_map_sampler,
            dir,
            clamp(lod_game, 0.0, max_mip),
        ).rgb;
#endif
        return swtor_linear_to_srgb(clamp(env, vec3<f32>(0.0), vec3<f32>(1.0)));
    }
#endif
    let sky_t = clamp(R.y * 0.5 + 0.5, 0.0, 1.0);
    return mix(fallback * 0.65, fallback * 1.35 + vec3<f32>(0.15), sky_t);
}
#endif

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var out: FragmentOutput;
#ifdef BINDLESS
    // One material at a time (see `one_at_a_time`).
    let own = mesh[vertex_output.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    loop {
        let slot = one_at_a_time(own);
        if slot == own {
            out = shade(vertex_output, is_front, slot);
            break;
        }
    }
#else
    out = shade(vertex_output, is_front, 0u);
#endif
    return out;
}

fn shade(vertex_output: VertexOutput, is_front: bool, slot: u32) -> FragmentOutput {
    var pbr_input = pbr_input_from_material_slot(vertex_output, is_front, slot);

#ifdef PREPASS_PIPELINE
    return deferred_output(vertex_output, pbr_input);
#else
    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        out.color = pbr_input.material.base_color;
        out.color = main_pass_post_lighting_processing(pbr_input, out.color);
        return out;
    }

#ifdef BINDLESS
    let water_idx = water_indices[slot];
    let w = water_materials[water_idx.material];
    let ramp_texture = water_idx.ramp_texture;
    let ramp_sampler = water_idx.ramp_sampler;
    let rotation_map_1 = water_idx.rotation_map_1;
    let rotation_map_1_sampler = water_idx.rotation_map_1_sampler;
    let rotation_map_2 = water_idx.rotation_map_2;
    let rotation_map_2_sampler = water_idx.rotation_map_2_sampler;
    let depth_map = water_idx.depth_map;
    let depth_map_sampler = water_idx.depth_map_sampler;
    let swtor_local_lights = water_idx.local_lights;
    let surface_map = water_idx.surface_map;
    let surface_map_sampler = water_idx.surface_map_sampler;
    let room_lighting = water_idx.room_lighting;
    let cloud_texture = water_idx.cloud;
    let cloud_mask_texture = water_idx.cloud_mask;
#else
    let w = water_ext;
#endif
    // Game units, the same axes as the world: x and z across, y up.
    let pos_g = vertex_output.world_position.xyz * GAME_UNITS_PER_METRE;
    let to_eye = view_bindings::view.world_position - vertex_output.world_position.xyz;
    let dist_g = length(to_eye) * GAME_UNITS_PER_METRE;
    let V = normalize(to_eye);

    // Both normal maps, each tiled by its own scale and turned by its own
    // rotation, then scrolled. The game wraps each offset back by 1 when it
    // passes 1; the maps repeat, so `fract` samples the same places.
    let t = view_bindings::globals.time;
    let nm_offsets = fract(w.nm_velocity * t);
    let s1 = w.params3.x * pos_g.xz;
    let s2 = w.params3.y * pos_g.xz;
    var uv = vec4<f32>(
        s1.x * w.nm_turn.x - w.nm_turn.y * s1.y,
        s1.x * w.nm_turn.y + w.nm_turn.x * s1.y,
        s2.x * w.nm_turn.z - w.nm_turn.w * s2.y,
        s2.x * w.nm_turn.w + w.nm_turn.z * s2.y,
    ) + nm_offsets;
    // Domain warp: the first map, tiled by the surface map's scale, pushes
    // both lookups by up to a fifth of a repeat.
    let warp = tex_sample(rotation_map_1, rotation_map_1_sampler, w.params3.z * pos_g.xz).wy * 2.0 - vec2<f32>(1.0);
    uv = uv + vec4<f32>(warp, warp) * 0.2;
    let n1 = tex_sample(rotation_map_1, rotation_map_1_sampler, uv.xy).wy;
    let n2 = tex_sample(rotation_map_2, rotation_map_2_sampler, uv.zw).wy;
    // The tangent-space normal: x and y across the surface, z up.
    let tn = normalize(vec3<f32>((n1 + n2 - vec2<f32>(1.0)) * (2.0 * w.params2.y), 1.0));

    // The view-stabilised world normal: the across part is scaled by
    // `V.y² + 0.1`, so ripples fade when the water is seen from above.
    let flatten = V.y * V.y + 0.1;
    let N = normalize(vec3<f32>(tn.x * flatten, tn.z, tn.y * flatten));

    // Fresnel: `(1 - min(N·V, 0.4))⁴ + (1 - N.y) * 10`.
    let ndotv = dot(N, V);
    let nv = min(ndotv, 0.4);
    let f1 = select(1.0, 1.0 - nv, nv >= 0.0);
    let fresnel_raw = f1 * f1 * f1 * f1 + (1.0 - N.y) * 10.0;

    // The depth map's two curves: the opacity curve and the specular mask,
    // which is 0 up to the first bend and 1 past the second.
    let depth = tex_sample(depth_map, depth_map_sampler, vertex_output.uv).r;
    let depth_alpha = clamp(water_knee_curve(depth, 0.0, w.alpha1.xyz, w.alpha2), 0.0, 1.0);
    let spec_mask = clamp((depth - w.alpha1.x) / max(w.alpha1.y - w.alpha1.x, 1e-6), 0.0, 1.0);

    // Opacity by viewing angle and by distance.
    let angle = 1.0 - w.params2.x * V.y;
    let shallow_part = min(angle, depth_alpha);
    let fresnel = clamp(fresnel_raw * min(shallow_part * 1.75, 1.0) * w.params3.w, 0.0, 1.0);
    let far = clamp((w.params.w * dist_g - 5.0) * 0.05, 0.0, 0.75);
    let far_alpha = min(depth_alpha * 3.0, 1.0) * angle * far;
    let base_alpha = max(fresnel, max(far_alpha, shallow_part));

    // The key light. The game's water reads the light in a frame where z is
    // up; here that is the world's y.
    let room_params = swtor_read_room_params(ramp_texture);
    var L = normalize(vec3<f32>(0.3, 0.8, 0.5));
    var key_col = vec3<f32>(1.0);
    let n_dir = view_bindings::lights.n_directional_lights;
    if n_dir > 0u {
        let key_idx = swtor_primary_dir_light_index(n_dir);
        let key = &view_bindings::lights.directional_lights[key_idx];
        L = normalize((*key).direction_to_light);
        if room_params.w > 0.5 {
            key_col = swtor_read_diffuse_tint(ramp_texture) * max(room_params.z, 0.25);
        } else {
            key_col = clamp(swtor_linear_to_srgb((*key).color.rgb * 0.00025), vec3<f32>(0.05), vec3<f32>(2.0));
        }
    }
    // The scrolling clouds cap how high the light counts as standing. They do
    // not scale it, so water under a low light looks the same with them. The
    // first normal map's sampler repeats and is linear, as the clouds need.
    let sun_mask = swtor_world_sun_mask(
        room_lighting, vertex_output.world_position.xyz,
        cloud_texture, rotation_map_1_sampler, cloud_mask_texture,
    );
    let light_up = min(sun_mask * 0.4 + 0.6, L.y);
    let ramp_col = swtor_sample_ramp(ramp_texture, ramp_sampler, light_up, 1.0) * key_col;

    // The sun glint: the light's direction across the surface, turned away
    // from the light, with the rippled normal's part along it taken out.
    let across = vec2<f32>(L.x, L.z);
    let away = select(vec2<f32>(0.0), -across / max(length(across), 1e-6), dot(across, across) > 1e-12);
    let a3 = vec3<f32>(away, 0.0);
    let rt = a3 - tn * dot(a3, tn);
    let glint_dir = vec3<f32>(rt.x, rt.z, rt.y);
    let max_spec_power = swtor_specular_aa_max_power(N);
    let spec_power = min(w.alpha1.w * 63.0 + 1.0, max_spec_power);
    let spec = pow(clamp(dot(glint_dir, V), 0.0, 1.0), spec_power) * (2.0 * w.gloss_color.x);

    // Local-light specular reflections for indoor pools and fountains
    // (`SWTOR_LIGHT_FLAG_DO_WATER`).
    var local_spec = vec3<f32>(0.0);
    swtor_set_surface_room(ramp_texture);
    let cell = swtor_light_cell(
        swtor_local_lights, vertex_output.world_position.xyz, vertex_output.position.xy,
    );
    loop {
        let now = one_at_a_time(cell);
        if now == cell {
            let count = swtor_cell_count(swtor_local_lights, now);
            for (var ci: u32 = 0u; ci < count; ci = ci + 1u) {
                let li = swtor_cell_light(swtor_local_lights, now, ci);
                if !swtor_listed_light_reaches(
                    swtor_local_lights, li, vertex_output.world_position.xyz, SWTOR_SURFACE_WATER,
                ) {
                    continue;
                }
                let light = swtor_listed_light(swtor_local_lights, li);
                if (light.flags_meta.y & SWTOR_LIGHT_FLAG_DO_SPECULAR) == 0u || light.color_intensity.w <= 0.0001 {
                    continue;
                }
                let to_light = light.pos_range.xyz - vertex_output.world_position.xyz;
                let dist_sq = dot(to_light, to_light);
                let range_m = max(light.pos_range.w, 0.1);
                if dist_sq >= range_m * range_m {
                    continue;
                }
                let dist = sqrt(max(dist_sq, 1e-6));
                let light_type = light.flags_meta.x;
                let L_loc = select(to_light / dist, -light.dir_cos_outer.xyz, light_type == SWTOR_LIGHT_TYPE_DIRECTIONAL);
                let ndotl_loc = dot(N, L_loc);
                if ndotl_loc <= 0.0 {
                    continue;
                }
                let rf = clamp(1.0 - dist_sq / (range_m * range_m), 0.0, 1.0);
                var atten = rf * rf;
                if light_type != SWTOR_LIGHT_TYPE_OMNI && light_type != SWTOR_LIGHT_TYPE_DIRECTIONAL {
                    let cd = dot(light.dir_cos_outer.xyz, -L_loc);
                    let cos_outer = light.dir_cos_outer.w;
                    let cos_inner = max(light.proj_right_cos_inner.w, cos_outer + 0.001);
                    let cone = clamp((cd - cos_outer) / (cos_inner - cos_outer), 0.0, 1.0);
                    atten = atten * cone * cone;
                }
                if atten < 0.0078125 {
                    continue;
                }
                let R_loc = reflect(-L_loc, N);
                let rdotv_loc = clamp(dot(R_loc, V), 0.0, 1.0);
                let s_loc = pow(rdotv_loc, spec_power) * atten * w.params3.w;
                local_spec = local_spec + light.color_intensity.rgb * w.gloss_color.rgb * s_loc;
            }
            break;
        }
    }

    var alpha = clamp(spec * spec_mask + base_alpha, 0.0, 1.0);
#ifdef DEPTH_PREPASS
    let scene_ndc = prepass_depth(vertex_output.position, 0u);
    if scene_ndc > 0.00001 {
        let scene_z = depth_ndc_to_view_z(scene_ndc);
        let frag_z = depth_ndc_to_view_z(vertex_output.position.z);
        let shore_fade = clamp((frag_z - scene_z) / 0.25, 0.0, 1.0);
        alpha = alpha * shore_fade;
    }
    // The foam is worked out apart from that fade, so it still shows where the
    // water itself is almost gone.
    var foam = 0.0;
    if w.params.z > 0.5 && length(to_eye) < FOAM_FADE_END {
        let away = water_foam_distance(vertex_output.position, vertex_output.world_position.xyz, scene_ndc);
        foam = water_foam(away, fwidth(away), vertex_output.world_position.xz, length(to_eye));
    }
#endif

    // The water's own colour, from shallow to deep along the opacity curve,
    // with the glint added; lit by the ramp, then blended toward the
    // environment reflection by the Fresnel term.
    var body = mix(w.shallow_color.rgb, w.deep_color.rgb, depth_alpha);
    var glint = spec;
    // The surface map lies over that colour by its own alpha and dims the
    // glint there. Its layer comes from the depth by a curve of its own. Most
    // bodies have none, and skip the sample.
    if w.params2.z > 0.5 {
        let layer = clamp(water_knee_curve(depth, w.alpha3.w, w.alpha3.xyz, w.alpha4), 0.0, 1.0);
        let at = (pos_g.xz + tn.xy * 0.01) * w.params3.z;
        let detail = water_surface_sample(surface_map, surface_map_sampler, vec3<f32>(at, layer));
        body = mix(body, detail.rgb, detail.a);
        glint = spec * (1.0 - w.params2.w * detail.a);
    }
    let surface = body + glint * w.params3.w;
    let R = reflect(-V, N);
    let env = water_environment(R, min(dist_g * 0.75, 2.7), ramp_col);
    var lit_srgb = mix(ramp_col * surface, env, fresnel) + local_spec * spec_mask;
#ifdef DEPTH_PREPASS
    // The foam takes the same light as the water's body, and the fog below. The
    // alpha is only the water's opacity, because a blended draw leaves the
    // frame's bloom amount alone. Foam moves the opacity to its own cover.
    if foam > 0.0 {
        let foamed = mix(alpha, FOAM_COVER, foam);
        lit_srgb = mix(lit_srgb, ramp_col * FOAM_COLOR, clamp(foam * FOAM_COVER / foamed, 0.0, 1.0));
        alpha = foamed;
    }
#endif

    // The game's water takes the fog by distance alone, without the sky's part.
    let fogged = swtor_apply_fog_no_sky(lit_srgb, vertex_output.world_position.xyz, ramp_texture);
    let final_srgb = clamp(fogged.rgb + SWTOR_MIN_RETURN_COLOR, vec3<f32>(0.0), vec3<f32>(1.0));
    out.color = vec4<f32>(swtor_srgb_to_linear(final_srgb), alpha);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
