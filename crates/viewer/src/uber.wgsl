// SWTOR `Uber` world material shader for OpenHero.
//
// Replaces Bevy's GGX PBR with SWTOR's exact decompiled `Uber` lighting model:
// 2D ramp lighting, Phong specular (`gloss.a * 63 + 1`), stylized rim light,
// hemisphere sky reflection, per-pixel contrast curve (`1.08 - 0.13 * NdotL * shadow`),
// and additive local lights.
//
// The same shader draws `UberEnvBlend`: an area's environment blend (moss,
// sand, snow, grime) laid over the material by how much the surface faces
// up, before the lighting runs.

#import bevy_pbr::{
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
    pbr_types::{
        PbrInput,
        STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT,
        STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
    },
}
#ifdef BINDLESS
#import bevy_pbr::pbr_bindings::{material_indices, material_array}
#else
#import bevy_pbr::pbr_bindings::{material, base_color_texture, base_color_sampler}
#endif
#import bevy_pbr::mesh_functions
#import viewer::swtor_lighting::{
    apply_swtor_uber_lighting_with_lamps_and_fog,
    swtor_extract_gloss_srgb,
    swtor_linear_to_srgb,
    swtor_prepare_fog,
    swtor_srgb_to_linear,
}
#import viewer::swtor_char_lighting::{
    SWTOR_SURFACE_GRANNY,
    swtor_eval_uber_local_light_one,
    swtor_light_cell,
    swtor_light_cell_index,
    swtor_listed_light,
    swtor_listed_light_near,
    swtor_set_local_specular_aa,
}
#import bevy_pbr::mesh_view_bindings as view_bindings
#import viewer::swtor_tex::tex_sample
#endif
#ifdef BINDLESS
#import bevy_pbr::mesh_bindings::mesh
#endif

struct UberMaterialUniform {
    spec_power_scale: f32,
    apply_contrast_gamma: u32,
    _pad0: u32,
    _pad1: u32,
    env_params1: vec4<f32>,
    env_params2: vec4<f32>,
    // x: the blend is drawn; y: its crevice-map switch; z: the material's
    // `envBlendMaterialTileMult`.
    env_extra: vec4<f32>,
}

#ifdef BINDLESS
// Every material of a batch shares these; a mesh's slot picks its own row.
struct UberMaterialIndices {
    material: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
    env_diffuse: u32,
    env_diffuse_sampler: u32,
    env_normal: u32,
    env_normal_sampler: u32,
    local_lights: u32,
    gobo_atlas: u32,
    falloff_ramp: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(110)
var<storage> uber_indices: array<UberMaterialIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(111)
var<storage> uber_materials: array<UberMaterialUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> uber_material: UberMaterialUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var ramp_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var env_blend_diffuse: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var env_blend_diffuse_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var env_blend_normal: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
var env_blend_normal_sampler: sampler;
#ifndef PREPASS_PIPELINE
@group(#{MATERIAL_BIND_GROUP}) @binding(107)
var swtor_local_lights: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(108)
var swtor_gobo_atlas_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(109)
var swtor_falloff_ramp_texture: texture_2d<f32>;
#endif
#endif

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
#ifdef PREPASS_PIPELINE
    var pbr_input = pbr_input_from_standard_material(vertex_output, is_front);
#ifdef MAY_DISCARD
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);
#endif
    return deferred_output(vertex_output, pbr_input);
#else
    var out: FragmentOutput;
#ifdef BINDLESS
    let slot = mesh[vertex_output.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let pbr_bound = material_indices[slot];
    let material = material_array[pbr_bound.material];
    let base_color_texture = pbr_bound.base_color_texture;
    let base_color_sampler = pbr_bound.base_color_sampler;
    let bound = uber_indices[slot];
    let uber_ext = uber_materials[bound.material];
    let ramp_texture = bound.ramp_texture;
    let ramp_sampler = bound.ramp_sampler;
    let env_blend_diffuse = bound.env_diffuse;
    let env_blend_diffuse_sampler = bound.env_diffuse_sampler;
    let env_blend_normal = bound.env_normal;
    let env_blend_normal_sampler = bound.env_normal_sampler;
    let swtor_local_lights = bound.local_lights;
    let swtor_gobo_atlas_texture = bound.gobo_atlas;
    let swtor_falloff_ramp_texture = bound.falloff_ramp;
#else
    let uber_ext = uber_material;
#endif
#ifdef UBER_ENV_BLEND
    if (material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u && uber_ext.env_extra.x <= 0.5 {
#else
    if (material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
#endif
        var base_color = material.base_color;
#ifdef VERTEX_COLORS
        base_color = base_color * vertex_output.color;
#endif
#ifdef VERTEX_UVS_A
        if (material.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
            let uv = (material.uv_transform * vec3<f32>(vertex_output.uv, 1.0)).xy;
#ifdef BINDLESS
            base_color = base_color * tex_sample(base_color_texture, base_color_sampler, uv);
#else
            base_color = base_color * textureSample(base_color_texture, base_color_sampler, uv);
#endif
        }
#endif
#ifdef MAY_DISCARD
        base_color = alpha_discard(material, base_color);
#endif
        var pbr_input: PbrInput;
        pbr_input.material = material;
        pbr_input.world_position = vertex_output.world_position;
        pbr_input.frag_coord = vertex_output.position;
        pbr_input.is_orthographic = view_bindings::view.clip_from_view[3].w == 1.0;
        out.color = main_pass_post_lighting_processing(pbr_input, base_color);
        return out;
    }

    var pbr_input = pbr_input_from_standard_material(vertex_output, is_front);
#ifdef MAY_DISCARD
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);
#endif
    var diffuse_srgb = swtor_linear_to_srgb(pbr_input.material.base_color.rgb);
#ifdef UBER_ENV_BLEND
#ifdef VERTEX_UVS_A
    if uber_ext.env_extra.x > 0.5 {
        let p1 = uber_ext.env_params1;
        let p2 = uber_ext.env_params2;
        // The layer tiles by the material's first texture coordinates, the
        // blend's own scale, the material's multiplier and the placed
        // model's own x scale.
        let world_from_local = mesh_functions::get_world_from_local(vertex_output.instance_index);
        let x_scale = length(world_from_local[0].xyz);
        let env_uv = vertex_output.uv * (p2.y * uber_ext.env_extra.z * x_scale);
        let env_d = tex_sample(env_blend_diffuse, env_blend_diffuse_sampler, env_uv);
        let env_n = tex_sample(env_blend_normal, env_blend_normal_sampler, env_uv);
        let vn = normalize(pbr_input.world_normal);
        let mapped = normalize(pbr_input.N);
        // How much the layer covers: the upward part of the surface (mixed
        // between the model's own normal and the mapped one), pushed by the
        // layer's alpha. The crevice term needs the material's packed
        // rotation map, which is not kept; it is left out.
        var cover = clamp(p1.z * (mapped.y - vn.y) + vn.y + p1.w, 0.0, 1.0);
        cover = clamp((cover - 0.5) * p2.x + env_d.a, 0.0, 1.0);
        // The colour blends by `cover * p1.y`, in the game's sRGB terms.
        let colour_mix = clamp(cover * p1.y, 0.0, 1.0);
        let env_srgb = swtor_linear_to_srgb(env_d.rgb);
        diffuse_srgb = mix(diffuse_srgb, env_srgb, colour_mix);
        // The gloss exponent moves toward the blend's own (`p1.x`).
        let gloss_a = clamp((1.0 - pbr_input.material.perceptual_roughness) / 0.85, 0.0, 1.0);
        pbr_input.material.perceptual_roughness = 1.0 - 0.85 * mix(gloss_a, clamp(p1.x, 0.0, 1.0), cover);
#ifdef VERTEX_TANGENTS
        // The layer's normal, in the model's tangent frame. The game's y
        // runs the other way from Bevy's bitangent, as for every unpacked
        // normal map here.
        let ex = env_n.a * 2.0 - 1.0;
        let ey = env_n.g * 2.0 - 1.0;
        let ez = sqrt(max(1.0 - ex * ex - ey * ey, 0.0));
        let t = normalize(vertex_output.world_tangent.xyz);
        let b = vertex_output.world_tangent.w * cross(vn, t);
        let env_normal = normalize(t * ex - b * ey + vn * ez);
        let normal_mix = clamp(cover - p2.z, 0.0, 1.0) * clamp(p1.y, 0.0, 1.0);
        pbr_input.N = normalize(mix(mapped, env_normal, normal_mix));
#endif
    }
#endif
#endif
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        out.color = vec4<f32>(swtor_srgb_to_linear(diffuse_srgb), pbr_input.material.base_color.a);
    } else {
        // The placed lamps, each through its own ramp, falloff and projected
        // map, as the characters take them.
        let gloss = swtor_extract_gloss_srgb(pbr_input, diffuse_srgb);
        let view_z = dot(vec4<f32>(
            view_bindings::view.view_from_world[0].z,
            view_bindings::view.view_from_world[1].z,
            view_bindings::view.view_from_world[2].z,
            view_bindings::view.view_from_world[3].z,
        ), pbr_input.world_position);
        var lamps = vec3<f32>(0.0);
        let N = normalize(pbr_input.N);
        let geom_N = normalize(pbr_input.world_normal);
        let V = normalize(pbr_input.V);
        swtor_set_local_specular_aa(N);
        let fog = swtor_prepare_fog(pbr_input.world_position.xyz, ramp_texture);
        if !fog.fully_fogged {
            let cell = swtor_light_cell(swtor_local_lights, pbr_input.world_position.xyz);
            for (var ci: u32 = 0u; ci < cell.count; ci = ci + 1u) {
                let li = swtor_light_cell_index(swtor_local_lights, cell, ci);
                let near = swtor_listed_light_near(
                    swtor_local_lights, li, pbr_input.world_position.xyz, SWTOR_SURFACE_GRANNY,
                );
                if !near.reaches {
                    continue;
                }
                lamps = lamps + swtor_eval_uber_local_light_one(
                    pbr_input, N, geom_N, V, diffuse_srgb, gloss, view_z,
                    uber_ext.spec_power_scale, uber_ext.apply_contrast_gamma != 0u, SWTOR_SURFACE_GRANNY,
                    swtor_listed_light(swtor_local_lights, near), swtor_gobo_atlas_texture,
                    swtor_falloff_ramp_texture, ramp_sampler,
                );
            }
        }
        out.color = apply_swtor_uber_lighting_with_lamps_and_fog(
            pbr_input,
            ramp_texture,
            ramp_sampler,
            uber_ext.spec_power_scale,
            uber_ext.apply_contrast_gamma != 0u,
            lamps,
            fog,
            N,
            V,
            diffuse_srgb,
            gloss,
            view_z,
        );
    }
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
