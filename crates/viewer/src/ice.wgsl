// SWTOR `Ice#firstPass` shader for OpenHero.
//
// Evaluates SWTOR's exact tangent-space subsurface parallax refraction
// (`(-V_ts.xy / abs(V_ts.z + 2.0)) * 25.0 * saturate(V_ts.z * 2.0) * 0.00195312`)
// sampled at mip LOD 3.0, combined with ramp lighting, Phong specular
// (`gloss.a * 63 + 1`), stylized rim light, hemisphere sky reflection, an
// environment reflection that turns slowly about the vertical axis, and
// additive local lights.

#import bevy_pbr::{
    mesh_view_bindings::view,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, calculate_view, prepare_world_normal},
    pbr_types::STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT,
}
#ifdef BINDLESS
#import bevy_pbr::{
    mesh_bindings::mesh,
    pbr_bindings::material_indices,
}
#import bevy_render::bindless::{
    bindless_samplers_filtering,
    bindless_textures_2d,
}
#else
#import bevy_pbr::pbr_bindings::{base_color_texture, base_color_sampler}
#endif

#ifdef PREPASS_PIPELINE
#import bevy_pbr::{
    prepass_io::{VertexOutput, FragmentOutput},
    pbr_deferred_functions::deferred_output,
}
#else
#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings as view_bindings,
    pbr_functions::main_pass_post_lighting_processing,
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
}
#import viewer::swtor_lighting::{
    apply_swtor_uber_lighting_with_lamps_and_fog,
    swtor_extract_gloss,
    swtor_linear_to_srgb,
    swtor_prepare_fog,
    swtor_set_bloom_numbers,
    swtor_set_reflection,
    swtor_set_sun_mask,
    swtor_world_alpha,
    swtor_world_reflection,
    swtor_world_sun_mask,
}
#import viewer::swtor_tex::{tex_level, tex_sample}
#import bevy_pbr::utils::one_at_a_time
#import viewer::swtor_char_lighting::{
    SWTOR_SURFACE_GRANNY,
    swtor_eval_uber_local_light_one,
    swtor_cell_count,
    swtor_cell_light,
    swtor_light_cell,
    swtor_listed_light,
    swtor_listed_light_reaches,
    swtor_set_surface_room,
    swtor_set_local_specular_aa,
}
#endif

struct IceMaterialUniform {
    parallax_depth: f32,
    mip_lod: f32,
    has_gloss: f32,
    has_mask: f32,
    // The environment reflection's intensity, blur, contrast and gloss tint.
    reflection: vec4<f32>,
}

#ifdef BINDLESS
struct IceIndices {
    material: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
    local_lights: u32,
    gobo_atlas_texture: u32,
    falloff_ramp_texture: u32,
    room_lighting: u32,
    cloud: u32,
    cloud_sampler: u32,
    cloud_mask: u32,
    gloss_map: u32,
    detail_map: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(112)
var<storage> ice_indices: array<IceIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(113)
var<storage> ice_materials: array<IceMaterialUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> ice_ext: IceMaterialUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var ramp_sampler: sampler;
#ifndef PREPASS_PIPELINE
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var swtor_local_lights: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var swtor_gobo_atlas_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var swtor_falloff_ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
var room_lighting: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(107)
var cloud_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(108)
var cloud_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(109)
var cloud_mask_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(110)
var gloss_map: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(111)
var detail_map: texture_2d<f32>;
#endif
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
    var pbr_input = pbr_input_from_standard_material(vertex_output, is_front);
#ifdef MAY_DISCARD
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);
#endif

#ifdef PREPASS_PIPELINE
    return deferred_output(vertex_output, pbr_input);
#else
    var out: FragmentOutput;
#ifdef BINDLESS
    let slot = mesh[vertex_output.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let ice_idx = ice_indices[slot];
    let ice_ext = ice_materials[ice_idx.material];
    let ramp_texture = ice_idx.ramp_texture;
    let ramp_sampler = ice_idx.ramp_sampler;
    let swtor_local_lights = ice_idx.local_lights;
    let swtor_gobo_atlas_texture = ice_idx.gobo_atlas_texture;
    let swtor_falloff_ramp_texture = ice_idx.falloff_ramp_texture;
    let room_lighting = ice_idx.room_lighting;
    let cloud_texture = ice_idx.cloud;
    let cloud_sampler = ice_idx.cloud_sampler;
    let cloud_mask_texture = ice_idx.cloud_mask;
    let gloss_map = ice_idx.gloss_map;
    let detail_map = ice_idx.detail_map;
#endif
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        // An unlit solid surface does not bloom.
        out.color = vec4<f32>(
            pbr_input.material.base_color.rgb,
            swtor_world_alpha(pbr_input.material.flags, pbr_input.material.base_color.a, 0.0),
        );
        out.color = main_pass_post_lighting_processing(pbr_input, out.color);
        return out;
    }

    var gloss = swtor_extract_gloss(pbr_input);
    // What the environment reflection is weighed by: the diffuse's alpha.
    var refl_mask = pbr_input.material.base_color.a;
#ifdef VERTEX_UVS
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
        let is_ortho = view.clip_from_view[3].w == 1.0;
        let V = calculate_view(vertex_output.world_position, is_ortho);
        let N = normalize(prepare_world_normal(vertex_output.world_normal, false, is_front));
        let TBN = cotangent_frame(N, vertex_output.world_position.xyz, vertex_output.uv);
        let V_ts = normalize(vec3<f32>(dot(V, TBN[0]), dot(V, TBN[1]), dot(V, TBN[2])));
        // Exact `Ice#firstPass` subsurface parallax formula (`mip LOD 3.0`).
        let denom = max(abs(V_ts.z + 2.0), 0.25);
        let fade = clamp(V_ts.z * 2.0, 0.0, 1.0);
        let parallax_uv = vertex_output.uv + (-V_ts.xy / denom) * ice_ext.parallax_depth * fade;
#ifdef BINDLESS
        let base_tex = material_indices[slot].base_color_texture;
        let base_samp = material_indices[slot].base_color_sampler;
        let deep_ice = textureSampleLevel(
            bindless_textures_2d[base_tex],
            bindless_samplers_filtering[base_samp],
            parallax_uv,
            ice_ext.mip_lod,
        );
#else
        let deep_ice = textureSampleLevel(
            base_color_texture,
            base_color_sampler,
            parallax_uv,
            ice_ext.mip_lod,
        );
#endif
        pbr_input.material.base_color = vec4<f32>(deep_ice.rgb, pbr_input.material.base_color.a);
        refl_mask = deep_ice.a;
#ifdef BINDLESS
        let base_color_sampler = base_samp;
#endif
        if ice_ext.has_gloss > 0.5 {
            let gloss_uv = (pbr_input.material.uv_transform * vec3<f32>(vertex_output.uv, 1.0)).xy;
            gloss = tex_sample(gloss_map, base_color_sampler, gloss_uv);
        }
#ifdef SWTOR_WORLD_ENVMAP
        if ice_ext.has_mask > 0.5 {
            refl_mask = tex_level(detail_map, base_color_sampler, parallax_uv, ice_ext.mip_lod).a;
        }
#endif
    }
#endif

    // `Ice#firstPass` uses ramp + Phong + rim + sky reflection without the contrast gamma curve,
    // plus unified SWTOR local lights via the spatial light grid.
    var diffuse_srgb = swtor_linear_to_srgb(pbr_input.material.base_color.rgb);
    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z,
    ), pbr_input.world_position);
    let N_lit = normalize(pbr_input.N);
    let geom_N = normalize(pbr_input.world_normal);
    let V_lit = normalize(pbr_input.V);
    swtor_set_local_specular_aa(N_lit);
    var lamps = vec3<f32>(0.0);
    let fog = swtor_prepare_fog(pbr_input.world_position.xyz, ramp_texture);
    if !fog.fully_fogged {
#ifdef SWTOR_WORLD_ENVMAP
        // The reflected direction turns about the vertical axis at a quarter
        // of a radian a second.
        let turn = fract(view_bindings::globals.time * 0.0397887 + 0.5) * 6.2831853 - 3.1415927;
        let turn_cos = cos(turn);
        let turn_sin = sin(turn);
        let dir = reflect(-V_lit, N_lit);
        let turned = vec3<f32>(
            dir.x * turn_cos + dir.z * turn_sin,
            dir.y,
            dir.z * turn_cos - dir.x * turn_sin,
        );
        let reflected = swtor_world_reflection(
            N_lit, V_lit, turned, gloss, refl_mask, ice_ext.reflection,
        );
        swtor_set_reflection(reflected.rgb);
        diffuse_srgb = diffuse_srgb * reflected.w;
#endif
        swtor_set_sun_mask(swtor_world_sun_mask(
            room_lighting, pbr_input.world_position.xyz,
            cloud_texture, cloud_sampler, cloud_mask_texture,
        ));
        swtor_set_surface_room(ramp_texture);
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
                        swtor_local_lights, li, pbr_input.world_position.xyz, SWTOR_SURFACE_GRANNY,
                    ) {
                        continue;
                    }
                    lamps = lamps + swtor_eval_uber_local_light_one(
                        pbr_input, N_lit, geom_N, V_lit, diffuse_srgb, gloss, view_z,
                        63.0, false, SWTOR_SURFACE_GRANNY, 1.0,
                        swtor_listed_light(swtor_local_lights, li), swtor_gobo_atlas_texture,
                        swtor_falloff_ramp_texture, ramp_sampler,
                    );
                }
                break;
            }
        }
    }
    swtor_set_bloom_numbers(room_lighting);
    out.color = apply_swtor_uber_lighting_with_lamps_and_fog(
        pbr_input,
        ramp_texture,
        ramp_sampler,
        63.0,
        false,
        lamps,
        fog,
        N_lit,
        V_lit,
        diffuse_srgb,
        gloss,
        view_z,
    );
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
