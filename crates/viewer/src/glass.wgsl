// SWTOR `Glass#firstPass` shader for OpenHero.
//
// Glass shows only what it reflects: the hemisphere sky reflection tinted by
// the gloss colour, and the environment map weighed by a ramp toward the
// edges. The highlight adds to how much the glass covers and not to its
// colour. The library packs the two numbers the game reads of the maps into
// the drawn diffuse: the diffuse map's alpha as a grey colour, which weighs
// the reflection, and the rotation map's opacity in alpha.

#import bevy_pbr::{
    mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
    mesh_view_bindings as view_bindings,
    mesh_view_types,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
    shadows,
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
    swtor_fetch_directional_shadow_tiered,
    swtor_shadow_tier,
    swtor_linear_to_srgb,
    swtor_add_glow,
    swtor_extract_gloss_srgb,
    swtor_sample_ramp,
    swtor_read_room_params,
    swtor_read_diffuse_tint,
    swtor_specular_aa_max_power,
    swtor_primary_dir_light_index,
    swtor_resolve_world_room_light,
    swtor_world_reflection,
    swtor_world_sun_mask,
    swtor_apply_fog,
}
#import viewer::swtor_tex::{tex_load, tex_sample}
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
#ifdef BINDLESS
#import bevy_pbr::mesh_bindings::mesh
#endif

struct GlassMaterialUniform {
    glass_params: vec4<f32>,
    // The environment reflection's intensity, blur, contrast and gloss tint.
    reflection: vec4<f32>,
    // x: the raw gloss map is bound; y: the most the glass covers.
    surface: vec4<f32>,
}

#ifdef BINDLESS
struct GlassMaterialIndices {
    material: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
    local_lights: u32,
    gobo_atlas: u32,
    falloff_ramp: u32,
    room_lighting: u32,
    cloud: u32,
    cloud_sampler: u32,
    cloud_mask: u32,
    gloss_map: u32,
    gloss_sampler: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(112)
var<storage> glass_indices: array<GlassMaterialIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(113)
var<storage> glass_materials: array<GlassMaterialUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> glass_material: GlassMaterialUniform;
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
var gloss_sampler: sampler;
#endif
#endif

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
#ifdef BINDLESS
    let slot = mesh[vertex_output.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let bound = glass_indices[slot];
    let glass_ext = glass_materials[bound.material];
    let ramp_texture = bound.ramp_texture;
    let ramp_sampler = bound.ramp_sampler;
    let swtor_local_lights = bound.local_lights;
    let swtor_gobo_atlas_texture = bound.gobo_atlas;
    let swtor_falloff_ramp_texture = bound.falloff_ramp;
    let room_lighting = bound.room_lighting;
    let cloud_texture = bound.cloud;
    let cloud_sampler = bound.cloud_sampler;
    let cloud_mask_texture = bound.cloud_mask;
    let gloss_map = bound.gloss_map;
    let gloss_sampler = bound.gloss_sampler;
#else
    let glass_ext = glass_material;
#endif
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        out.color = pbr_input.material.base_color;
        out.color = main_pass_post_lighting_processing(pbr_input, out.color);
        return out;
    }

    let N = normalize(pbr_input.N);
    let V = normalize(pbr_input.V);
    let refl_mask = swtor_linear_to_srgb(pbr_input.material.base_color.rgb).r;
    let opacity = pbr_input.material.base_color.a;
    var gloss = swtor_extract_gloss_srgb(pbr_input, vec3<f32>(refl_mask));
#ifdef VERTEX_UVS_A
    if glass_ext.surface.x > 0.5 {
        let gloss_uv = (pbr_input.material.uv_transform * vec3<f32>(vertex_output.uv, 1.0)).xy;
        gloss = tex_sample(gloss_map, gloss_sampler, gloss_uv);
    }
#endif
    let room_params = swtor_read_room_params(ramp_texture);
    let sky_refl_scale = select(0.45, room_params.y, room_params.w > 0.5);

    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z,
    ), pbr_input.world_position);

    var L = normalize(vec3<f32>(0.3, 0.8, 0.5));
    var ndotl = dot(N, L);
    var term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
    var shadow_vis: f32 = 1.0;
    var key_col = vec3<f32>(1.0);
    let n_dir = view_bindings::lights.n_directional_lights;
    if n_dir > 0u {
        let key_idx = swtor_primary_dir_light_index(n_dir);
        let key = &view_bindings::lights.directional_lights[key_idx];
        let casts = ((*key).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
        let t6 = tex_load(ramp_texture, vec2<i32>(6, 3));
        let room_light = swtor_resolve_world_room_light(
            ramp_texture, t6.w,
            normalize((*key).direction_to_light), casts,
        );
        L = room_light.xyz;
        ndotl = dot(N, L);
        term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
        if term > 0.0
                && (pbr_input.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                && room_light.w > 0.5 {
            shadow_vis = swtor_fetch_directional_shadow_tiered(
                key_idx, pbr_input.world_position, pbr_input.world_normal, view_z,
                pbr_input.frag_coord.xy, swtor_shadow_tier(t6.z),
            );
        }
        if room_params.w > 0.5 {
            key_col = swtor_read_diffuse_tint(ramp_texture) * max(room_params.z, 0.25);
        } else {
            key_col = clamp(swtor_linear_to_srgb((*key).color.rgb * 0.00025), vec3<f32>(0.05), vec3<f32>(2.0));
        }
    }

    let sun_mask = swtor_world_sun_mask(
        room_lighting, pbr_input.world_position.xyz,
        cloud_texture, cloud_sampler, cloud_mask_texture,
    );
    let shadow_term = shadow_vis * sun_mask * term;
    let base_light = swtor_sample_ramp(ramp_texture, ramp_sampler, ndotl, shadow_term) * key_col;

    // The highlight, which only makes the glass cover more.
    let spec_power = min(gloss.a * 63.0 + 1.0, swtor_specular_aa_max_power(N));
    let spec_term = pow(clamp(dot(reflect(-L, N), V), 0.0, 1.0), spec_power);

    // Hemisphere sky reflection.
    let R = reflect(-V, N);
    let gloss_sat = clamp(gloss.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let gloss_att = 1.0 - dot(gloss_sat, vec3<f32>(0.4, 0.5, 0.1)) * 0.6;
    let body = base_light * gloss_att * gloss_sat
        * pow(abs(R.y * 0.5 + 0.5), gloss.a * 16.0 + 3.0) * sky_refl_scale;

    // The environment reflection grows from the angle `glass_params.y` names
    // to full at the one `glass_params.z` names.
    let gp = glass_ext.glass_params;
    let span = gp.y - gp.z;
    let grazing = clamp(1.0 - dot(N, V), 0.0, 1.0) - (1.0 - gp.y);
    let edge = clamp(grazing / select(span, 1e-4, abs(span) < 1e-4), 0.0, 1.0);
    let reflected = swtor_world_reflection(N, V, R, gloss, refl_mask, glass_ext.reflection);
    var lit_srgb = body + reflected.rgb * edge * mix(base_light, vec3<f32>(1.0), shadow_term);

    // How much it covers is taken from its own colour, before the lamps and
    // the fog.
    let cover = clamp(dot(lit_srgb, vec3<f32>(0.3, 0.6, 0.1)), 0.0, 1.0);
    let alpha = min(clamp(cover + opacity * gp.x + spec_term, 0.0, 1.0), glass_ext.surface.y);

    let geom_N = normalize(pbr_input.world_normal);
    swtor_set_local_specular_aa(N);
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
                lit_srgb = lit_srgb + swtor_eval_uber_local_light_one(
                    pbr_input, N, geom_N, V, vec3<f32>(0.0), gloss, view_z,
                    63.0, false, SWTOR_SURFACE_GRANNY, 1.0,
                    swtor_listed_light(swtor_local_lights, li), swtor_gobo_atlas_texture,
                    swtor_falloff_ramp_texture, ramp_sampler,
                );
            }
            break;
        }
    }

    let fogged = swtor_apply_fog(lit_srgb, pbr_input.world_position.xyz, ramp_texture);
    let shown = clamp(fogged.rgb + SWTOR_MIN_RETURN_COLOR, vec3<f32>(0.0), vec3<f32>(1.0));
    // The glow is added in sRGB after the fog, as on every world surface.
    let emissive_atten = clamp(1.4 - fogged.w, 0.0, 1.0);
    out.color = vec4<f32>(swtor_add_glow(shown, pbr_input.material.emissive.rgb, emissive_atten), alpha);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
