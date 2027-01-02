// SWTOR `Eye` character eyeball shader for OpenHero.
//
// Implements dual-normal unpacking from raw `rotationMap1` (`N_fwd` and
// inverted-XY `N_inv`), `iris_mask = clamp((abs(nx) + abs(ny)) * 10.0, 0.0, 1.0)`,
// 35% half-Lambert wrap, `+0.3` diffuse and `+0.2` specular floor lift,
// `pow(9.0)` iris highlight via `reflect(-N_fwd, N_inv) * gloss.rgb`, and
// `pow(25.0)` corneal wet glint with `0.0` sclera floor.

#import viewer::swtor_tex::{tex_sample}
#import bevy_pbr::{
    mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
    mesh_view_bindings as view_bindings,
    mesh_view_types,
    pbr_functions,
    pbr_functions::alpha_discard,
    pbr_fragment::pbr_input_from_material_slot,
    shadows,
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
#import viewer::swtor_char_lighting::{
    SWTOR_SURFACE_CHARACTER,
    swtor_cell_count,
    swtor_cell_light,
    swtor_light_cell,
    swtor_listed_light,
    swtor_listed_light_reaches,
    swtor_read_bloom_params,
    swtor_set_character_room,
    SWTOR_MIN_RETURN_COLOR,
    swtor_fetch_directional_shadow_ex,
    swtor_sample_cloud_shadow,
    swtor_linear_to_srgb,
    swtor_srgb_to_linear,
    swtor_sample_ramp,
    swtor_read_room_params,
    swtor_read_diffuse_tint,
    swtor_resolve_character_light,
    swtor_eval_css_lighting,
    swtor_eval_eye_local_light_one,
    swtor_primary_dir_light_index,
    swtor_apply_character_fog,
    swtor_output_bloom_alpha,
    swtor_spec_bloom,
    swtor_player_dissolve_should_discard,
    swtor_sample_envmap_reflection,
}
#endif

struct EyeMaterialUniform {
    flags: u32,
    dissolve_factor: f32,
    _pad0: u32,
    _pad1: u32,
    reflection_params: vec4<f32>,
}

#ifdef BINDLESS
// Every material of a batch shares these; a mesh's slot picks its own row of
// numbers, and a texture or sampler is its number in the shared arrays.
#import bevy_pbr::mesh_bindings::mesh
struct MaterialIndices {
    material: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
    rotation_map_texture: u32,
    rotation_map_sampler: u32,
    gloss_map_texture: u32,
    gloss_map_sampler: u32,
    unused_107: u32,
    unused_108: u32,
    unused_109: u32,
    unused_110: u32,
    unused_111: u32,
    unused_112: u32,
    unused_113: u32,
    unused_114: u32,
    unused_115: u32,
    unused_116: u32,
    unused_117: u32,
    unused_118: u32,
    unused_119: u32,
    swtor_lighting_texels: u32,
    swtor_cloud_texture: u32,
    swtor_cloud_sampler: u32,
    swtor_cloud_mask_texture: u32,
    unused_124: u32,
    swtor_local_lights: u32,
    swtor_gobo_atlas_texture: u32,
    swtor_falloff_ramp_texture: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(130)
var<storage> bound_indices: array<MaterialIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(131)
var<storage> bound_materials: array<EyeMaterialUniform>;
var<private> eye_ext: EyeMaterialUniform;
var<private> ramp_texture: u32;
var<private> ramp_sampler: u32;
var<private> rotation_map_texture: u32;
var<private> rotation_map_sampler: u32;
var<private> gloss_map_texture: u32;
var<private> gloss_map_sampler: u32;
var<private> swtor_lighting_texels: u32;
var<private> swtor_cloud_texture: u32;
var<private> swtor_cloud_sampler: u32;
var<private> swtor_cloud_mask_texture: u32;
var<private> swtor_local_lights: u32;
var<private> swtor_gobo_atlas_texture: u32;
var<private> swtor_falloff_ramp_texture: u32;

/// Picks the material of the mesh being drawn.
fn bind_material(slot: u32) {
    let bound = bound_indices[slot];
    eye_ext = bound_materials[bound.material];
    ramp_texture = bound.ramp_texture;
    ramp_sampler = bound.ramp_sampler;
    rotation_map_texture = bound.rotation_map_texture;
    rotation_map_sampler = bound.rotation_map_sampler;
    gloss_map_texture = bound.gloss_map_texture;
    gloss_map_sampler = bound.gloss_map_sampler;
    swtor_lighting_texels = bound.swtor_lighting_texels;
    swtor_cloud_texture = bound.swtor_cloud_texture;
    swtor_cloud_sampler = bound.swtor_cloud_sampler;
    swtor_cloud_mask_texture = bound.swtor_cloud_mask_texture;
    swtor_local_lights = bound.swtor_local_lights;
    swtor_gobo_atlas_texture = bound.swtor_gobo_atlas_texture;
    swtor_falloff_ramp_texture = bound.swtor_falloff_ramp_texture;
}
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> eye_ext: EyeMaterialUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var ramp_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var rotation_map_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var rotation_map_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var gloss_map_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
var gloss_map_sampler: sampler;
#ifndef PREPASS_PIPELINE
@group(#{MATERIAL_BIND_GROUP}) @binding(120)
var swtor_lighting_texels: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(121)
var swtor_cloud_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(122)
var swtor_cloud_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(123)
var swtor_cloud_mask_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(125)
var swtor_local_lights: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(126)
var swtor_gobo_atlas_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(127)
var swtor_falloff_ramp_texture: texture_2d<f32>;
#endif

/// A material with a bind group of its own has nothing to pick.
fn bind_material(slot: u32) {}
#endif

fn cotangent_frame(N: vec3<f32>, p: vec3<f32>, uv: vec2<f32>) -> mat3x3<f32> {
    let dp1 = dpdx(p);
    let dp2 = dpdy(p);
    let duv1 = dpdx(uv);
    let duv2 = dpdy(uv);

    let dp2perp = cross(dp2, N);
    let dp1perp = cross(N, dp1);
    let T = dp2perp * duv1.x + dp1perp * duv2.x;
    let B = dp2perp * duv1.y + dp1perp * duv2.y;

    let invmax = inverseSqrt(max(dot(T, T), dot(B, B)) + 1e-8);
    return mat3x3<f32>(T * invmax, B * invmax, N);
}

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
    bind_material(slot);
    let in = vertex_output;
    let geom_N = normalize(pbr_functions::prepare_world_normal(in.world_normal, false, is_front));

    var pbr_input = pbr_input_from_material_slot(in, is_front, slot);
    // The diffuse's own alpha weighs the environment reflection. The alpha
    // test overwrites it on an opaque surface.
    let refl_mask = pbr_input.material.base_color.a;
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);

#ifdef PREPASS_PIPELINE
    return deferred_output(in, pbr_input);
#else
#ifdef PLAYER_DISSOLVE
    if swtor_player_dissolve_should_discard(pbr_input.frag_coord.xy, eye_ext.dissolve_factor) {
        discard;
    }
#endif

    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        out.color = vec4<f32>(
            swtor_srgb_to_linear(pbr_input.material.base_color.rgb),
            // An unlit solid surface does not bloom.
            swtor_output_bloom_alpha(
                pbr_input.material.flags,
                pbr_input.material.base_color.a,
                0.0,
                0.0,
                swtor_lighting_texels,
                vec2<f32>(1.0, 0.0),
                1.0,
            ),
        );
        out.color = main_pass_post_lighting_processing(pbr_input, out.color);
        return out;
    }

    let V = normalize(pbr_input.V);
    // Character diffuse maps upload as `Rgba8Unorm`, so GPU bilinear filtering
    // runs directly in gamma space without sRGB-to-linear round-tripping.
    let diffuse_srgb = pbr_input.material.base_color.rgb;

    var N_fwd = geom_N;
    var N_inv = geom_N;
    var iris_mask: f32 = 0.0;
    var gloss = vec4<f32>(0.35, 0.35, 0.35, 0.65);
#ifdef VERTEX_UVS
    if (eye_ext.flags & 1u) != 0u {
        let rot = tex_sample(rotation_map_texture, rotation_map_sampler, in.uv);
        let nx = rot.a * 2.0 - 1.0;
        let ny = -(rot.g * 2.0 - 1.0);
        let nz = sqrt(max(0.0, 1.0 - nx * nx - ny * ny));
        iris_mask = clamp((abs(nx) + abs(ny)) * 10.0, 0.0, 1.0);
#ifdef VERTEX_TANGENTS
        let T = normalize(in.world_tangent.xyz);
        let B = cross(geom_N, T) * in.world_tangent.w;
#else
        let TBN = cotangent_frame(geom_N, in.world_position.xyz, in.uv);
        let T = TBN[0];
        let B = TBN[1];
#endif
        N_fwd = normalize(nx * T + ny * B + nz * geom_N);
        N_inv = normalize(-nx * T - ny * B + nz * geom_N);
    }
    if (eye_ext.flags & 2u) != 0u {
        gloss = tex_sample(gloss_map_texture, gloss_map_sampler, in.uv);
    }
#endif
    let gloss_rgb = gloss.rgb;
    // The game's `Eye` shader has no ambient-occlusion variant.
    let ao = 1.0;

    let room_params = swtor_read_room_params(swtor_lighting_texels);
    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z,
    ), pbr_input.world_position);

    let n_dir = view_bindings::lights.n_directional_lights;
    var L = normalize(vec3<f32>(0.25, 0.65, 0.72));
    var shadow_vis: f32 = 1.0;
    let disable_self = (eye_ext.flags & (1u << 16u)) != 0u;
    let shadow_id = (eye_ext.flags >> 17u) & 0x7fffu;
    var key_col = vec3<f32>(1.0);
    if n_dir > 0u {
        let key_idx = swtor_primary_dir_light_index(n_dir);
        let key = &view_bindings::lights.directional_lights[key_idx];
        let global_shadows = ((*key).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
        let resolved = swtor_resolve_character_light(swtor_lighting_texels, normalize((*key).direction_to_light), global_shadows);
        L = resolved.xyz;
        let ndotl_inv_raw = dot(N_inv, L);
        let ndotl_inv_pre = mix(ndotl_inv_raw, ndotl_inv_raw * 0.5 + 0.5, 0.35);
        let term_pre = clamp((ndotl_inv_pre + 0.1) * 6.0, 0.0, 1.0);
        if (pbr_input.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && resolved.w > 0.5
            && term_pre > 0.0
        {
            shadow_vis = swtor_fetch_directional_shadow_ex(
                key_idx, pbr_input.world_position, pbr_input.world_normal, view_z, pbr_input.frag_coord.xy,
                swtor_lighting_texels, disable_self, shadow_id,
            );
        }
        if room_params.w > 0.5 {
            key_col = swtor_read_diffuse_tint(swtor_lighting_texels) * max(room_params.z, 0.25);
        } else {
            key_col = clamp(swtor_linear_to_srgb((*key).color.rgb * 0.00025), vec3<f32>(0.05), vec3<f32>(2.0));
        }
    }

    // 35% half-Lambert wrap on both forward and inverted normals.
    let ndotl_fwd_raw = dot(N_fwd, L);
    let ndotl_inv_raw = dot(N_inv, L);
    let ndotl_fwd_half = ndotl_fwd_raw * 0.5 + 0.5;
    let ndotl_fwd = mix(ndotl_fwd_raw, ndotl_fwd_half, 0.35);
    let ndotl_inv = mix(ndotl_inv_raw, ndotl_inv_raw * 0.5 + 0.5, 0.35);
    let term = clamp((ndotl_inv + 0.1) * 6.0, 0.0, 1.0);
    let cloud_shadow = swtor_sample_cloud_shadow(
        swtor_lighting_texels, pbr_input.world_position.xyz,
        swtor_cloud_texture, swtor_cloud_sampler, swtor_cloud_mask_texture,
    );
    let shadow_term = shadow_vis * term * cloud_shadow * ao;

    let ramp_col = swtor_sample_ramp(ramp_texture, ramp_sampler, ndotl_inv, shadow_term);
    let base_light = ramp_col * key_col;
    // `Eye` omits `cssKeyLight` and includes `cssAmbient` in both diffuse and specular light.
    let css = swtor_eval_css_lighting(swtor_lighting_texels, N_fwd, false);
    let eff_eye_light = base_light * css.base_weight + css.amb_rgb * ao;

    // +0.3 diffuse lift and +0.2 specular lift.
    let diff_light = eff_eye_light + vec3<f32>(0.3);
    let spec_light = eff_eye_light + vec3<f32>(0.2);

    // `#envmap` cubemap reflection on the eyeball surface (only when `UsesReflection` is set).
    let env_sample = swtor_sample_envmap_reflection(
        N_fwd,
        V,
        gloss,
        refl_mask,
        eye_ext.reflection_params,
    );
    let env_diffuse = diffuse_srgb * env_sample.w;

    // Iris inner highlight (`pow(9.0)` via `reflect(-N_fwd, N_inv) * gloss.rgb`).
    let R_iris = reflect(-N_fwd, N_inv);
    let iris_base = diffuse_srgb * (gloss_rgb * ao) * 1.2
        * pow(clamp(dot(R_iris, V), 0.0, 1.0), 9.0);
#ifdef MINSPEC
    // The reduced shader does not shape the highlight by the iris or by the
    // light's side, and it has no corneal glint.
    let iris_spec = iris_base;
    let cornea_glint = 0.0;
#else
    let iris_spec = iris_base * (iris_mask * 2.5 + 0.5) * clamp(ndotl_fwd * 6.0, 0.0, 1.0);

    // Corneal wet glint (`pow(25.0)` with `0.0` sclera floor).
    let L_cornea = normalize(V * 0.6 + L * vec3<f32>(0.4, 0.2, 0.4));
    let R_cornea = reflect(-L_cornea, N_fwd);
    let cornea_gate = clamp(mix(ndotl_fwd, ndotl_fwd_half, 0.5) * 6.0, 0.0, 1.0);
    let cornea_glint = pow(clamp(dot(R_cornea, V), 0.0, 1.0), 25.0)
        * (iris_mask * 1.1)
        * cornea_gate
        * ao;
#endif

    // `Eye#firstPass#envmap` adds the clamped environment reflection directly.
    var lit_srgb = env_diffuse * diff_light
        + spec_light * (iris_spec + vec3<f32>(cornea_glint))
        + env_sample.rgb;
    swtor_set_character_room(swtor_lighting_texels);
    let cell = swtor_light_cell(
        swtor_local_lights, pbr_input.world_position.xyz, pbr_input.frag_coord.xy,
    );
    loop {
        let now = one_at_a_time(cell);
        if now == cell {
            let count = swtor_cell_count(swtor_local_lights, now);
            for (var ci: u32 = 0u; ci < count; ci = ci + 1u) {
                let li = swtor_cell_light(swtor_local_lights, now, ci);
                if !swtor_listed_light_reaches(
                    swtor_local_lights, li, pbr_input.world_position.xyz, SWTOR_SURFACE_CHARACTER,
                ) {
                    continue;
                }
                lit_srgb = lit_srgb + swtor_eval_eye_local_light_one(
                    pbr_input, N_fwd, N_inv, geom_N, V, diffuse_srgb, gloss_rgb, iris_mask, view_z,
                    swtor_listed_light(swtor_local_lights, li), swtor_gobo_atlas_texture, swtor_falloff_ramp_texture, ramp_sampler,
                );
            }
            break;
        }
    }
    let emissive_srgb = pbr_input.material.emissive.rgb;
    let diff_max = max(diffuse_srgb.r, max(diffuse_srgb.g, diffuse_srgb.b));
    let emis_max = max(emissive_srgb.r, max(emissive_srgb.g, emissive_srgb.b));
    let emissive_mask = select(0.0, clamp(emis_max / max(diff_max, 0.001), 0.0, 1.0), emis_max > 0.0001);
    lit_srgb = lit_srgb * (1.0 - emissive_mask);

    let fogged = swtor_apply_character_fog(lit_srgb, pbr_input.world_position.xyz, swtor_lighting_texels);
    let emissive_atten = clamp(1.4 - fogged.w, 0.0, 1.0);
    let final_srgb = clamp(fogged.rgb + SWTOR_MIN_RETURN_COLOR, vec3<f32>(0.0), vec3<f32>(1.0))
        + emissive_srgb * emissive_atten;
    let spec_bloom = swtor_spec_bloom(
        vec3<f32>(1.0),
        gloss_rgb,
        shadow_term,
        clamp(cornea_glint, 0.0, 1.0),
        swtor_read_bloom_params(swtor_lighting_texels).zw,
    );
    let out_alpha = swtor_output_bloom_alpha(
        pbr_input.material.flags,
        pbr_input.material.base_color.a,
        spec_bloom,
        emissive_mask * emissive_atten,
        swtor_lighting_texels,
        vec2<f32>(1.0, 0.0),
        1.0,
    );

    out.color = vec4<f32>(swtor_srgb_to_linear(final_srgb), out_alpha);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
