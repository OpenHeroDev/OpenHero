// SWTOR's small shaders without lamps: `NoShadeTexFogged`, `EmissiveOnly`,
// `NoShadeTex`, `DiffuseFlat`, `SimpleParallax`, `SDFTransition` and `Cloud`.
//
// One define picks the family, so each draws only its own steps. The colours
// are worked out in the space the game stores them in and turned linear at the
// end. The frame's alpha is each pixel's bloom amount.

#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings as view_bindings,
}
#ifdef BINDLESS
#import bevy_pbr::{
    mesh_bindings::mesh,
    pbr_bindings::{material_array, material_indices},
}
#else
#import bevy_pbr::pbr_bindings::{base_color_sampler, base_color_texture, material}
#endif
#import viewer::swtor_lighting::{
    SWTOR_MIN_RETURN_COLOR,
    swtor_apply_fog_no_sky,
    swtor_linear_to_srgb,
    swtor_primary_dir_light_index,
    swtor_read_diffuse_tint,
    swtor_read_room_params,
    swtor_resolve_world_room_light,
    swtor_sample_ramp,
    swtor_srgb_to_linear,
}
#import viewer::swtor_tex::{tex_load, tex_sample}

struct FlatUniform {
    // The colour; then the alpha test's cut, the picture's and the bloom's
    // share of the colour and the highest opacity; then the family's own.
    numbers: array<vec4<f32>, 6>,
}

#ifdef BINDLESS
struct FlatIndices {
    material: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
    second_map: u32,
    second_sampler: u32,
    mask_map: u32,
    mask_sampler: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(107)
var<storage> flat_indices: array<FlatIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(108)
var<storage> flat_materials: array<FlatUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> flat_material: FlatUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var ramp_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var second_map: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var second_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var mask_map: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
var mask_sampler: sampler;
#endif

// The view direction in the frame of the surface's texture coordinates, from
// the way both change across the screen.
fn flat_view_ts(N: vec3<f32>, p: vec3<f32>, uv: vec2<f32>, to_eye: vec3<f32>) -> vec3<f32> {
    let dp1 = dpdx(p);
    let dp2 = dpdy(p);
    let duv1 = dpdx(uv);
    let duv2 = dpdy(uv);
    let dp2perp = cross(dp2, N);
    let dp1perp = cross(N, dp1);
    let T = dp2perp * duv1.x + dp1perp * duv2.x;
    let B = dp2perp * duv1.y + dp1perp * duv2.y;
    let scale = inverseSqrt(max(max(dot(T, T), dot(B, B)), 1e-20));
    return vec3<f32>(dot(to_eye, T) * scale, dot(to_eye, B) * scale, dot(to_eye, N));
}

@fragment
fn fragment(vertex_output: VertexOutput) -> FragmentOutput {
#ifdef BINDLESS
    let slot = mesh[vertex_output.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let bound = flat_indices[slot];
    let ext = flat_materials[bound.material];
    let pbr_bound = material_indices[slot];
    let uv_transform = material_array[pbr_bound.material].uv_transform;
    let base_color_texture = pbr_bound.base_color_texture;
    let base_color_sampler = pbr_bound.base_color_sampler;
    let ramp_texture = bound.ramp_texture;
    let ramp_sampler = bound.ramp_sampler;
    let second_map = bound.second_map;
    let second_sampler = bound.second_sampler;
    let mask_map = bound.mask_map;
    let mask_sampler = bound.mask_sampler;
#else
    let ext = flat_material;
    let uv_transform = material.uv_transform;
#endif
    let tint = ext.numbers[0];
    let cut = ext.numbers[1].x;
    let glow = ext.numbers[1].y;
    let bloom_share = ext.numbers[1].z;
    let most = ext.numbers[1].w;
    let world = vertex_output.world_position.xyz;
    let to_eye = view_bindings::view.world_position - world;
#ifdef VERTEX_UVS_A
    var uv = (uv_transform * vec3<f32>(vertex_output.uv, 1.0)).xy;
#else
    var uv = vec2<f32>(0.0);
#endif

#ifdef FLAT_PARALLAX
    // The height map says how far behind the card each point lies.
    let view_ts = normalize(flat_view_ts(normalize(vertex_output.world_normal), world, uv, to_eye));
    let height = tex_sample(mask_map, mask_sampler, uv).r * ext.numbers[2].x;
    uv = uv - view_ts.xy * height * sign(view_ts.z) / 512.0;
#endif

    var alpha = 1.0;
    var bloom = 0.0;
    var srgb = vec3<f32>(0.0);

#ifdef FLAT_CLOUD
    let p1 = ext.numbers[2];
    let p2 = ext.numbers[3];
    let p3 = ext.numbers[4];
    let p4 = ext.numbers[5];
    let time = view_bindings::globals.time;
    let N = normalize(vertex_output.world_normal);
    // The game measures the world in units of ten metres.
    let eye_ts = flat_view_ts(N, world, uv, to_eye) * 0.1;
    let shift = -eye_ts.xy * (p1.w / max(abs(eye_ts.z), 1e-4)) * clamp(2.0 * eye_ts.z, 0.0, 1.0);
    let uv_near = uv + shift / 1024.0;
    let uv_far = uv + shift / 512.0;
    let move_a = fract(time * p1.xy * p1.z);
    let move_b = fract(time * p2.xy * p2.z);
    // Each copy looks up three depths, and the nearer ones cover the others.
    let a0 = tex_sample(base_color_texture, base_color_sampler, uv * p1.z + move_a);
    let a1 = tex_sample(base_color_texture, base_color_sampler, uv_near * p1.z + move_a);
    let a2 = tex_sample(base_color_texture, base_color_sampler, uv_far * p1.z + move_a);
    let b0 = tex_sample(base_color_texture, base_color_sampler, -uv * p2.z - move_b);
    let b1 = tex_sample(base_color_texture, base_color_sampler, -uv_near * p2.z - move_b);
    let b2 = tex_sample(base_color_texture, base_color_sampler, -uv_far * p2.z - move_b);
    let layer_a = mix(
        mix(vec4<f32>(swtor_linear_to_srgb(a0.rgb), a0.a), vec4<f32>(swtor_linear_to_srgb(a1.rgb), a1.a), a0.a),
        vec4<f32>(swtor_linear_to_srgb(a2.rgb), a2.a),
        a1.a,
    );
    let layer_b = mix(
        mix(vec4<f32>(swtor_linear_to_srgb(b0.rgb), b0.a), vec4<f32>(swtor_linear_to_srgb(b1.rgb), b1.a), b0.a),
        vec4<f32>(swtor_linear_to_srgb(b2.rgb), b2.a),
        b1.a,
    );
    let cloud = mix(layer_a, layer_b, layer_a.a + layer_b.a);
#ifdef VERTEX_UVS_B
    let cover_uv = vertex_output.uv_b;
#else
    let cover_uv = uv;
#endif
    let cover = tex_sample(mask_map, mask_sampler, cover_uv + fract(time * p3.xy)).r;

    var L = normalize(vec3<f32>(0.3, 0.8, 0.5));
    var key_col = vec3<f32>(1.0);
    let n_dir = view_bindings::lights.n_directional_lights;
    if n_dir > 0u {
        let key = &view_bindings::lights.directional_lights[swtor_primary_dir_light_index(n_dir)];
        L = swtor_resolve_world_room_light(
            ramp_texture, tex_load(ramp_texture, vec2<i32>(6, 3)).w,
            normalize((*key).direction_to_light), false,
        ).xyz;
        let room_params = swtor_read_room_params(ramp_texture);
        if room_params.w > 0.5 {
            key_col = swtor_read_diffuse_tint(ramp_texture) * max(room_params.z, 0.25);
        } else {
            key_col = clamp(swtor_linear_to_srgb((*key).color.rgb * 0.00025), vec3<f32>(0.05), vec3<f32>(2.0));
        }
    }
    let lit = swtor_sample_ramp(ramp_texture, ramp_sampler, dot(N, L) + 2.0 * p3.w, 0.5) * key_col;
    // The clouds glow around the sun behind them.
    let sun = pow(max(clamp(dot(-normalize(to_eye), L), 0.0, 1.0), 1e-5), max(p2.w, 1e-3));
    let away = clamp((length(to_eye) * 0.1 - p4.z) / select(p4.w - p4.z, -1e-3, abs(p4.w - p4.z) < 1e-3), 0.0, 1.0);
    alpha = clamp(cloud.a * cover * (away * (p4.x - p4.y) + p4.y), 0.0, 1.0);
    srgb = cloud.rgb * lit + cloud.rgb * sun
        + vec3<f32>(clamp(((0.5 - alpha) * p3.z + 0.5) * sun, 0.0, 1.0));
#else
    let sampled = tex_sample(base_color_texture, base_color_sampler, uv);
    var colour = vec4<f32>(swtor_linear_to_srgb(sampled.rgb), sampled.a);

#ifdef FLAT_TRANSITION
    // The wipe's edge runs from one key to the other once, over and over, or
    // back and forth.
    let params = ext.numbers[2];
    let keys = ext.numbers[3];
    let cycle = view_bindings::globals.time / max(params.x, 1e-3);
    var phase = clamp(cycle, 0.0, 1.0);
    if params.y > 1.5 {
        phase = fract(cycle);
    }
    phase = clamp(phase, keys.x, keys.z);
    if params.y > 2.5 && fract(floor(cycle) * 0.5) > 0.25 {
        phase = 1.0 - phase;
    }
    let edge = 1.0 - mix(keys.y, keys.w, phase);
    let other = tex_sample(second_map, second_sampler, uv);
    let wipe = (tex_sample(mask_map, mask_sampler, uv).g - edge) / max(params.z, 1e-4);
    let weight = mix(clamp(wipe, 0.0, 1.0), clamp(abs(wipe), 0.0, 1.0), params.w);
    colour = mix(colour, vec4<f32>(swtor_linear_to_srgb(other.rgb), other.a), weight);
#endif

#ifdef FLAT_UNSHADED
    srgb = colour.rgb;
    if colour.a < cut {
        discard;
    }
#else
#ifdef FLAT_FOGGED
    srgb = colour.rgb;
#ifndef FLAT_ADDITIVE
    bloom = 1.0;
#endif
#else
    srgb = colour.rgb * tint.rgb;
#ifdef FLAT_EMISSIVE
    // Nearly black parts of a sign are left out.
    if dot(colour.rgb, vec3<f32>(0.299, 0.587, 0.114)) - colour.a * 0.0078125 < 0.0078125 {
        discard;
    }
#else
#ifndef FLAT_TRANSITION
    if colour.a * tint.a < cut {
        discard;
    }
#ifdef FLAT_PLAIN
    alpha = min(most, colour.a * tint.a);
#endif
#else
    if colour.a < cut {
        discard;
    }
#endif
#endif
#endif

#ifndef FLAT_PLAIN
#ifndef FLAT_PARALLAX
    // These shaders' fog has no sky part.
    var fogged = swtor_apply_fog_no_sky(srgb, world, ramp_texture);
#ifdef FLAT_ADDITIVE
    // The game's fog is black while it draws an additive surface.
    fogged = vec4<f32>(srgb * (1.0 - fogged.w), fogged.w);
#endif
#ifdef FLAT_EMISSIVE
    // The fog dims a sign and never colours it.
    srgb = srgb * clamp(1.4 - fogged.w, 0.0, 1.0) * clamp(glow + 0.5 * bloom_share, 0.0, 1.0);
    bloom = clamp(bloom_share, 0.0, 1.0);
#else
    srgb = clamp(fogged.rgb + SWTOR_MIN_RETURN_COLOR, vec3<f32>(0.0), vec3<f32>(1.0));
#endif
#endif
#endif
#endif

#ifdef FLAT_TRANSITION
    alpha = min(most, colour.a);
    bloom = clamp(bloom_share, 0.0, 1.0);
#ifdef FLAT_ADDITIVE
    srgb = srgb * glow;
#else
    bloom = bloom * alpha;
#endif
#endif
#endif

    var out: FragmentOutput;
#ifdef FLAT_SEE_THROUGH
    out.color = vec4<f32>(swtor_srgb_to_linear(srgb), alpha);
#else
    out.color = vec4<f32>(swtor_srgb_to_linear(srgb), bloom);
#endif
    return out;
}
