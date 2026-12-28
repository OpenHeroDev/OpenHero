// SWTOR `Waterfall#firstPass` shader for OpenHero.
//
// Two copies of the diffuse map move over each other, mixed by the alpha of a
// third moving map. Two moving copies of the normal map make the ripples. The
// water reflects the environment map toward its edges, takes the room's light
// without shadows, and covers what is behind it by its own mask.

#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_functions,
    mesh_view_bindings as view_bindings,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::main_pass_post_lighting_processing,
}
#ifdef BINDLESS
#import bevy_pbr::mesh_bindings::mesh
#import bevy_pbr::pbr_bindings::material_indices
#else
#import bevy_pbr::pbr_bindings::{base_color_texture, base_color_sampler}
#endif
#import viewer::swtor_lighting::{
    SWTOR_MIN_RETURN_COLOR,
    swtor_apply_fog,
    swtor_linear_to_srgb,
    swtor_primary_dir_light_index,
    swtor_read_diffuse_tint,
    swtor_read_room_params,
    swtor_resolve_world_room_light,
    swtor_sample_ramp,
    swtor_srgb_to_linear,
    swtor_world_environment,
}
#import viewer::swtor_tex::{tex_load, tex_sample}

struct WaterfallUniform {
    // `waterfallParams1` to `5`, then `diffuseFlatColorProp` with 1 in its
    // last place when the normal map's blue channel says where it glows.
    numbers: array<vec4<f32>, 6>,
    // x: the reflection's intensity; y: the most the water covers.
    surface: vec4<f32>,
}

#ifdef BINDLESS
struct WaterfallIndices {
    material: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
    mask_map: u32,
    mask_sampler: u32,
    ripple_map: u32,
    ripple_sampler: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(107)
var<storage> waterfall_indices: array<WaterfallIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(108)
var<storage> waterfall_materials: array<WaterfallUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> waterfall_material: WaterfallUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var ramp_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var mask_map: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var mask_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var ripple_map: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
var ripple_sampler: sampler;
#endif

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
#ifdef BINDLESS
    let slot = mesh[vertex_output.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let bound = waterfall_indices[slot];
    let ext = waterfall_materials[bound.material];
    let ramp_texture = bound.ramp_texture;
    let ramp_sampler = bound.ramp_sampler;
    let mask_map = bound.mask_map;
    let mask_sampler = bound.mask_sampler;
    let ripple_map = bound.ripple_map;
    let ripple_sampler = bound.ripple_sampler;
    let base_color_texture = material_indices[slot].base_color_texture;
    let base_color_sampler = material_indices[slot].base_color_sampler;
#else
    let ext = waterfall_material;
#endif
    let pbr_input = pbr_input_from_standard_material(vertex_output, is_front);
    let geom_N = normalize(pbr_input.world_normal);
    let V = normalize(pbr_input.V);
    let p1 = ext.numbers[0];
    let p2 = ext.numbers[1];
    let p3 = ext.numbers[2];
    let p4 = ext.numbers[3];
    let p5 = ext.numbers[4];
    let flat_colour = ext.numbers[5].rgb;
    let glows = ext.numbers[5].w;

    // Every placed waterfall starts at a time of its own, up to ten seconds
    // apart.
    let place = mesh_functions::get_world_from_local(vertex_output.instance_index)[3].xyz;
    let start = fract(sin(dot(place, vec3<f32>(12.9898, 78.233, 37.719))) * 43758.547) * 10.0;
    let time = view_bindings::globals.time + start;

#ifdef VERTEX_UVS_A
    let uv = vertex_output.uv;
#else
    let uv = vec2<f32>(0.0);
#endif
#ifdef VERTEX_UVS_B
    let mask_uv = vertex_output.uv_b;
#else
    let mask_uv = uv;
#endif

    // The first copy of the diffuse map lies a little behind the surface. The
    // game's y axis runs the other way from Bevy's bitangent.
    var behind = vec2<f32>(0.0);
#ifdef VERTEX_TANGENTS
    let T = normalize(vertex_output.world_tangent.xyz);
    let B = vertex_output.world_tangent.w * cross(geom_N, T);
    let view_up = dot(V, geom_N);
    if view_up > 0.0 {
        let depth = min(2.0, 1.0 / view_up) * 25.0 / 512.0;
        behind = vec2<f32>(-dot(V, T), dot(V, B)) * depth;
    }
#endif
    let uv_a = p1.z * uv + behind + fract(time * p1.xy);
    let uv_b = -p2.z * uv - fract(time * p2.xy);
    let first = tex_sample(base_color_texture, base_color_sampler, uv_a);
    let second = tex_sample(base_color_texture, base_color_sampler, uv_b);
    let mixing = tex_sample(mask_map, mask_sampler, p3.z * uv + fract(time * p3.xy)).a;
    let colour = mix(swtor_linear_to_srgb(first.rgb), swtor_linear_to_srgb(second.rgb), mixing);
    let mask = mix(first.a, second.a, mixing) * tex_sample(mask_map, mask_sampler, mask_uv).g;
    // Bright foam reflects less.
    let clear = clamp(1.0 - p4.w * dot(colour, vec3<f32>(0.3, 0.6, 0.1)), 0.0, 1.0);

    var N = geom_N;
#ifdef VERTEX_TANGENTS
    let ripple_a = tex_sample(ripple_map, ripple_sampler, p4.z * uv + fract(time * p4.xy)).ag;
    let ripple_b = tex_sample(ripple_map, ripple_sampler, p5.z * uv + fract(time * p5.xy)).ag;
    let ripple = (ripple_a + ripple_b - vec2<f32>(1.0)) * 2.0 * p5.w;
    N = normalize(T * ripple.x - B * ripple.y + geom_N);
#endif

    // The room's light, which nothing shadows.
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
    let light = swtor_sample_ramp(ramp_texture, ramp_sampler, dot(geom_N, L), 1.0) * key_col;

    // The reflection grows from the angle `p2.w` names to full at the one
    // `p3.w` names.
    let span = p2.w - p3.w;
    let grazing = clamp(1.0 - dot(N, V), 0.0, 1.0) - (1.0 - p2.w);
    let edge = clamp(grazing / select(span, 1e-4, abs(span) < 1e-4), 0.0, 1.0);
    let reflected = swtor_world_environment(reflect(-V, N), 0.0).rgb * ext.surface.x * clear * edge;
    let highlight = clear * mask * pow(clamp(dot(reflect(-L, N), V), 0.0, 1.0), 64.0);

    let water = colour * (vec3<f32>(1.0) - flat_colour) + flat_colour;
    let body = water * (1.0 - edge * clamp(ext.surface.x, 0.0, 1.0) * clear);
    var lit = body * light + highlight * 2.0 * light + reflected;

    var glow = 0.0;
    if glows > 0.5 {
        glow = mix(
            tex_sample(ripple_map, ripple_sampler, uv_a).b,
            tex_sample(ripple_map, ripple_sampler, uv_b).b,
            mixing,
        );
        lit = lit * (1.0 - glow);
    }

    let shown = clamp(dot(reflected, vec3<f32>(0.3, 0.6, 0.1)) * mask, 0.0, 1.0);
    let cover = clamp(shown + mask * p1.w + clamp(highlight, 0.0, 1.0), 0.0, 1.0);

    let fogged = swtor_apply_fog(lit, pbr_input.world_position.xyz, ramp_texture);
    let final_srgb = clamp(fogged.rgb + SWTOR_MIN_RETURN_COLOR, vec3<f32>(0.0), vec3<f32>(1.0))
        + water * glow * clamp(1.4 - fogged.w, 0.0, 1.0);
    var out: FragmentOutput;
    out.color = vec4<f32>(swtor_srgb_to_linear(final_srgb), min(cover, ext.surface.y));
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
