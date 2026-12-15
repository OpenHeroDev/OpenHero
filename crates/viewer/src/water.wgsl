// SWTOR `Water#firstPass` shader for OpenHero.
//
// Evaluates dual-scrolling domain-warped normal maps, SWTOR's Fresnel
// `(1.0 - min(max(dot(N, V), 0.0), 0.4))^4 + (1.0 - N.y) * 10.0`,
// shallow-to-deep water color blend, ramp lighting, and specular highlights.

#import bevy_pbr::{
    mesh_view_bindings as view_bindings,
    pbr_bindings::{normal_map_texture, normal_map_sampler},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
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
    swtor_apply_fog,
}
#endif

struct WaterMaterialUniform {
    shallow_color: vec4<f32>,
    deep_color: vec4<f32>,
    nm_offsets: vec4<f32>,
    water_params: vec4<f32>,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> water_ext: WaterMaterialUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var ramp_sampler: sampler;

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(vertex_output, is_front);
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);

#ifdef PREPASS_PIPELINE
    return deferred_output(vertex_output, pbr_input);
#else
    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        out.color = pbr_input.material.base_color;
        out.color = main_pass_post_lighting_processing(pbr_input, out.color);
        return out;
    }

    let V = normalize(pbr_input.V);
    let world_xz = vertex_output.world_position.xz;
    let uv_scale = water_ext.water_params.x;
    let normal_scale = water_ext.water_params.y;

    // Dual-scrolling domain-warped normal maps (`Water#firstPass`).
    var N = vec3<f32>(0.0, 1.0, 0.0);
#ifdef STANDARD_MATERIAL_NORMAL_MAP
    let t = view_bindings::globals.time;
    let nm_offsets = vec4<f32>(
        fract(t * 0.018),
        fract(t * 0.011),
        fract(-t * 0.014),
        fract(t * 0.016),
    );
    let base_uv = world_xz * uv_scale;
    let warp_n = textureSample(normal_map_texture, normal_map_sampler, base_uv).xy * 2.0 - vec2<f32>(1.0);
    let uv1 = base_uv + nm_offsets.xy + warp_n * 0.2;
    let uv2 = base_uv * 1.37 + nm_offsets.zw + warp_n * 0.2;
    let n1 = textureSample(normal_map_texture, normal_map_sampler, uv1).xy;
    let n2 = textureSample(normal_map_texture, normal_map_sampler, uv2).xy;
    let sum_xy = (n1 + n2 - vec2<f32>(1.0)) * normal_scale;
    let nz = sqrt(max(1.0 - dot(sum_xy, sum_xy), 0.01));
    let wave_n = normalize(vec3<f32>(sum_xy.x, nz, sum_xy.y));
    // Perspective-stabilized water normal (`Water#firstPass`: `r1.z = V.y * V.y + 0.1`).
    let persp = V.y * V.y + 0.1;
    N = normalize(vec3<f32>(wave_n.x * persp, wave_n.y, wave_n.z * persp));
#endif

    // Exact `Water#firstPass` Fresnel formula.
    let ndotv = dot(N, V);
    let clamped_v = min(max(ndotv, 0.0), 0.4);
    let f1 = 1.0 - clamped_v;
    let f2 = f1 * f1;
    let fresnel_raw = f2 * f2 + (1.0 - N.y) * 10.0;
    let fresnel = clamp(fresnel_raw * water_ext.water_params.w, 0.0, 1.0);

    let room_params = swtor_read_room_params(ramp_texture);
    var L = normalize(vec3<f32>(0.3, 0.8, 0.5));
    var key_col = vec3<f32>(1.0);
    let n_dir = view_bindings::lights.n_directional_lights;
    if n_dir > 0u {
        let key_idx = swtor_primary_dir_light_index(n_dir);
        let key = &view_bindings::lights.directional_lights[key_idx];
        L = normalize((*key).direction_to_light);
        key_col = select(
            clamp(swtor_linear_to_srgb((*key).color.rgb * 0.00025), vec3<f32>(0.05), vec3<f32>(2.0)),
            swtor_read_diffuse_tint(ramp_texture) * max(room_params.z, 0.25),
            room_params.w > 0.5,
        );
    }

    let ndotl = dot(N, L);
    let ramp_col = swtor_sample_ramp(ramp_texture, ramp_sampler, ndotl, 1.0) * key_col;

    // Shallow-to-deep blend driven by grazing angle / depth.
    let depth_t = clamp(1.0 - V.y * 0.85, 0.15, 1.0);
    let water_body = mix(water_ext.shallow_color.rgb, water_ext.deep_color.rgb, depth_t);

    // Hemisphere sky reflection on the water surface.
    let VR = reflect(-V, N);
    let sky_t = clamp(normalize(VR).y * 0.5 + 0.5, 0.0, 1.0);
    let refl_col = mix(ramp_col * 0.65, ramp_col * 1.35 + vec3<f32>(0.15), sky_t);

    // Sun specular glint.
    let R = reflect(-L, N);
    let spec = pow(clamp(dot(R, V), 0.0, 1.0), water_ext.water_params.z) * 1.25;

    let lit_srgb = mix(water_body * ramp_col, refl_col, fresnel * 0.72) + key_col * spec;
    let alpha = clamp(max(fresnel, 0.55 + depth_t * 0.35) + spec * 0.35, 0.35, 0.96);

    let fogged = swtor_apply_fog(lit_srgb, pbr_input.world_position.xyz, ramp_texture);
    let final_srgb = clamp(fogged.rgb + SWTOR_MIN_RETURN_COLOR, vec3<f32>(0.0), vec3<f32>(1.0));
    out.color = vec4<f32>(swtor_srgb_to_linear(final_srgb), alpha);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
