// `Creature` character shader: per-pixel back-lit flush (`paletteMask.r`),
// skin wrap and velvet (`paletteMask.g`), hair/fur anisotropic sheen
// (`paletteMask.b`), `#usesFur`, and `*_fade` player dissolve.

#import viewer::swtor_tex::{tex_level, tex_sample}
#import bevy_pbr::{
    mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
    mesh_view_bindings as view_bindings,
    mesh_view_types,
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
#import viewer::swtor_lighting::swtor_world_reflection
#import viewer::swtor_char_lighting::{
    swtor_cell_count,
    swtor_cell_light,
    swtor_light_cell,
    swtor_listed_light,
    swtor_listed_light_reaches,
    swtor_set_local_specular_aa,
    swtor_read_bloom_params,
    swtor_set_character_room,
    SWTOR_MIN_RETURN_COLOR,
    SWTOR_SURFACE_CHARACTER,
    swtor_fetch_directional_shadow_ex,
    swtor_sample_cloud_shadow,
    swtor_linear_to_srgb,
    swtor_srgb_to_linear,
    swtor_extract_gloss,
    swtor_sample_ramp,
    swtor_read_room_params,
    swtor_read_diffuse_tint,
    swtor_resolve_character_light,
    swtor_eval_css_lighting,
    swtor_eval_uber_local_light_one,
    swtor_primary_dir_light_index,
    swtor_apply_character_fog,
    swtor_output_bloom_alpha,
    swtor_spec_bloom,
    swtor_player_dissolve_should_discard,
    swtor_fur_sheen,
    swtor_sample_ssao,
    swtor_char_ao,
    swtor_uber_ao,
    swtor_char_ao_brightness,
}
#endif

struct CreatureMaterialUniform {
    flush_tone: vec4<f32>,
    flags: u32,
    dissolve_factor: f32,
    _pad0: f32,
    _pad1: f32,
    // The environment reflection's intensity, blur, contrast and gloss tint.
    reflection: vec4<f32>,
}

#ifdef BINDLESS
// Every material of a batch shares these; a mesh's slot picks its own row of
// numbers, and a texture or sampler is its number in the shared arrays.
#import bevy_pbr::mesh_bindings::mesh
struct MaterialIndices {
    material: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
    gloss_map_texture: u32,
    gloss_map_sampler: u32,
    palette_mask_texture: u32,
    palette_mask_sampler: u32,
    direction_map_texture: u32,
    direction_map_sampler: u32,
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
var<storage> bound_materials: array<CreatureMaterialUniform>;
var<private> creature_ext: CreatureMaterialUniform;
var<private> ramp_texture: u32;
var<private> ramp_sampler: u32;
var<private> gloss_map_texture: u32;
var<private> gloss_map_sampler: u32;
var<private> palette_mask_texture: u32;
var<private> palette_mask_sampler: u32;
var<private> direction_map_texture: u32;
var<private> direction_map_sampler: u32;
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
    creature_ext = bound_materials[bound.material];
    ramp_texture = bound.ramp_texture;
    ramp_sampler = bound.ramp_sampler;
    gloss_map_texture = bound.gloss_map_texture;
    gloss_map_sampler = bound.gloss_map_sampler;
    palette_mask_texture = bound.palette_mask_texture;
    palette_mask_sampler = bound.palette_mask_sampler;
    direction_map_texture = bound.direction_map_texture;
    direction_map_sampler = bound.direction_map_sampler;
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
var<uniform> creature_ext: CreatureMaterialUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var ramp_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var gloss_map_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var gloss_map_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var palette_mask_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
var palette_mask_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(107)
var direction_map_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(108)
var direction_map_sampler: sampler;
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
    var pbr_input = pbr_input_from_material_slot(in, is_front, slot);
    // The diffuse's own alpha weighs the environment reflection. The alpha
    // test overwrites it on an opaque surface.
    let refl_mask = pbr_input.material.base_color.a;
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);

#ifdef PREPASS_PIPELINE
    return deferred_output(in, pbr_input);
#else
#ifdef PLAYER_DISSOLVE
    if swtor_player_dissolve_should_discard(pbr_input.frag_coord.xy, creature_ext.dissolve_factor) {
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

    let N = normalize(pbr_input.N);
    let V = normalize(pbr_input.V);
    var diffuse_srgb = pbr_input.material.base_color.rgb;
    var gloss: vec4<f32>;
    var mask = vec4<f32>(0.0, 0.0, 0.0, 0.0);
#ifdef VERTEX_UVS
    if (creature_ext.flags & 1u) != 0u {
        gloss = tex_sample(gloss_map_texture, gloss_map_sampler, in.uv);
    } else {
        gloss = swtor_extract_gloss(pbr_input);
    }
    if (creature_ext.flags & 2u) != 0u {
        mask = tex_sample(palette_mask_texture, palette_mask_sampler, in.uv);
    }
#else
    gloss = swtor_extract_gloss(pbr_input);
#endif
    let has_dir = (creature_ext.flags & 4u) != 0u;
    let uses_fur = (creature_ext.flags & 8u) != 0u;
    if uses_fur {
        gloss.a = gloss.a * 0.5;
    }

    let flush_mask = clamp(mask.r, 0.0, 1.0);
    let skin_w = clamp(mask.g, 0.0, 1.0);
    let hair_w = clamp(mask.b, 0.0, 1.0);
    let flush_tone = creature_ext.flush_tone.rgb;
    let flesh_brightness = creature_ext.flush_tone.w;

    // `Creature` scales gloss RGB down by `1.0 - skin_w * 0.25` on skin regions.
    // The reduced shader leaves the gloss as it is.
#ifndef MINSPEC
    gloss = vec4<f32>(gloss.rgb * (1.0 - skin_w * 0.25), gloss.a);
#endif
#ifdef SWTOR_WORLD_ENVMAP
    let reflected = swtor_world_reflection(
        N, V, reflect(-V, N), gloss, refl_mask, creature_ext.reflection,
    );
    diffuse_srgb = diffuse_srgb * reflected.w;
#endif

    let room_params = swtor_read_room_params(swtor_lighting_texels);
    let rim_scale = select(1.0, room_params.x, room_params.w > 0.5);
    let sky_refl_scale = select(0.35, room_params.y, room_params.w > 0.5);
    // The game's character ambient-occlusion curve. The cutscene key and
    // ambient are scaled by `0.25 + 0.75 * ao`.
    let ssao = swtor_sample_ssao(pbr_input.frag_coord.xy);
    let ao = swtor_char_ao(ssao);
    // The lamps take the world's curve.
    let lamp_ao = swtor_uber_ao(ssao);
    let css_ao = 0.25 + 0.75 * ao;
    let ao_sq = ao * ao;

    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z,
    ), pbr_input.world_position);

    let ambient_srgb = swtor_linear_to_srgb(view_bindings::lights.ambient_color.rgb * 0.0012);
    let n_dir = view_bindings::lights.n_directional_lights;

    var lit_srgb = vec3<f32>(0.0);
    var spec_bloom: f32 = 0.0;
    if n_dir > 0u {
        let key_idx = swtor_primary_dir_light_index(n_dir);
        let key = &view_bindings::lights.directional_lights[key_idx];
        let global_shadows = ((*key).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
        let resolved = swtor_resolve_character_light(swtor_lighting_texels, normalize((*key).direction_to_light), global_shadows);
        let L = resolved.xyz;
        let ndotl_raw = dot(N, L);
        let ndotv = dot(N, V);
#ifdef MINSPEC
        // The reduced shader wraps the light around neither skin nor hair.
        let ndotl = ndotl_raw;
#else
        let neg_ndotl = clamp(-ndotl_raw, 0.0, 1.0);
        let half_inv = 0.5 - 0.5 * ndotl_raw;
        let wrap_skin = mix(ndotl_raw + half_inv * 0.25, ndotl_raw, neg_ndotl * 0.25);
        let wrap_hair = mix(ndotl_raw + half_inv * 0.65, ndotl_raw, neg_ndotl * 0.5);
        let ndotl = mix(mix(ndotl_raw, wrap_skin, skin_w), wrap_hair, hair_w);
#endif
        let term = clamp((ndotl_raw + 0.25) * 6.0, 0.0, 1.0);

        var shadow_vis: f32 = 1.0;
        let disable_self = (creature_ext.flags & (1u << 16u)) != 0u;
        let shadow_id = (creature_ext.flags >> 17u) & 0x7fffu;
        if (pbr_input.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && resolved.w > 0.5
            && term > 0.0
        {
            shadow_vis = swtor_fetch_directional_shadow_ex(
                key_idx, pbr_input.world_position, pbr_input.world_normal, view_z, pbr_input.frag_coord.xy,
                swtor_lighting_texels, disable_self, shadow_id,
            );
        }
        let cloud_shadow = swtor_sample_cloud_shadow(
            swtor_lighting_texels, pbr_input.world_position.xyz,
            swtor_cloud_texture, swtor_cloud_sampler, swtor_cloud_mask_texture,
        );
        var key_col: vec3<f32>;
        if room_params.w > 0.5 {
            key_col = swtor_read_diffuse_tint(swtor_lighting_texels) * max(room_params.z, 0.25);
        } else {
            key_col = clamp(swtor_linear_to_srgb((*key).color.rgb * 0.00025), vec3<f32>(0.05), vec3<f32>(2.0));
        }

        let shadow_term = shadow_vis * term * cloud_shadow;

        let ramp_col = swtor_sample_ramp(ramp_texture, ramp_sampler, ndotl, shadow_term * ao)
            * swtor_char_ao_brightness(ndotl, ao, shadow_term);
        let light_boost = shadow_term * 0.15 * clamp(ndotl, 0.0, 1.0) + 0.925;
#ifdef MINSPEC
        let flush_back = vec3<f32>(0.0);
#else
        let flush_back = clamp(dot(-V, L), 0.0, 1.0) * flush_mask * flush_tone;
#endif
        let base_light = (ramp_col * light_boost + flush_back) * key_col;

        let shadow_lift = clamp(0.35 - ndotl_raw, 0.0, 1.0) * 0.1125;
        let css = swtor_eval_css_lighting(swtor_lighting_texels, N, false);
        let eff_light_no_lift = base_light * css.base_weight + css.key_rgb * css_ao;
        let eff_light = eff_light_no_lift + vec3<f32>(shadow_lift);

        let spec_shadow = clamp(shadow_term * 2.0 + 0.333, 0.0, 1.0) * ao;
        let R = reflect(-L, N);
        let rdotv = clamp(dot(R, V), 0.0, 1.0);
        let spec_term = pow(rdotv, gloss.a * 64.0 + 1.0);
        let phong_spec = (spec_shadow * gloss.rgb) * spec_term * clamp(ndotl_raw * 6.0, 0.0, 1.0);
        spec_bloom = swtor_spec_bloom(vec3<f32>(1.0), gloss.rgb, shadow_term, spec_term, swtor_read_bloom_params(swtor_lighting_texels).zw);

        let hair_tint = normalize(diffuse_srgb + vec3<f32>(0.05));
        var hair_spec = vec3<f32>(0.0);
        if has_dir && hair_w > 0.01 {
            let dir_uv = vec2<f32>(clamp(ndotl_raw, 0.0, 1.0), clamp(ndotv, 0.0, 1.0));
            let dir_s = tex_level(direction_map_texture, direction_map_sampler, dir_uv, 0.0).rgb;
#ifdef MINSPEC
            hair_spec = dir_s * gloss.rgb * eff_light_no_lift * ao;
#else
            let dir_hi = clamp(clamp(dir_s * dir_s - vec3<f32>(0.025), vec3<f32>(0.0), vec3<f32>(1.0)) * 2.0, vec3<f32>(0.0), vec3<f32>(1.0));
            let dir_soft = clamp((hair_tint + gloss.rgb) * dir_s * 0.3333, vec3<f32>(0.0), vec3<f32>(1.0));
            hair_spec = (dir_hi * gloss.rgb + dir_soft) * eff_light_no_lift * ao;
#endif
        }

        let flush_velvet = clamp((ndotl_raw - 0.27) * 3.0, 0.0, 1.0)
            * flesh_brightness * flush_tone * diffuse_srgb * skin_w;
        let eff_ambient = select(ambient_srgb * ao, vec3<f32>(0.0), room_params.w > 0.5) + css.amb_rgb * css_ao;
        lit_srgb = clamp(
            (diffuse_srgb + flush_velvet + phong_spec * (1.0 - hair_w)) * eff_light + diffuse_srgb * eff_ambient,
            vec3<f32>(0.0),
            vec3<f32>(1.0),
        );

        if uses_fur {
            lit_srgb = clamp(lit_srgb + swtor_fur_sheen(N, V, ndotl, diffuse_srgb) * eff_light, vec3<f32>(0.0), vec3<f32>(1.0));
        }

        let gloss_sum = clamp(dot(gloss.rgb, vec3<f32>(1.0)), 0.0, 0.35);
        let rim_up = clamp(N.y + 1.0, 0.0, 1.0);
        let one_minus_ndotv = clamp(1.0 - ndotv, 0.0, 1.0);
        let rim_fresnel_body = clamp((one_minus_ndotv - 0.25) * 1.6, 0.0, 1.0);
        let rim_back = clamp(clamp(-ndotl_raw * 4.0, 0.0, 1.0) + 0.5, 0.0, 1.0);
        let rim_body_f = clamp((0.2 + gloss_sum * 0.2) * rim_up * rim_fresnel_body * ao_sq, 0.0, 1.0) * rim_back;
        let rim_skin = mix(lit_srgb, eff_light_no_lift * rim_scale, rim_body_f);
#ifdef MINSPEC
        // The reduced shader gives hair the body's rim light and sky
        // reflection.
        lit_srgb = rim_skin + hair_spec * hair_w;
        let sky_gloss = clamp(gloss.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * ao_sq;
#else
        let rim_fresnel_hair = clamp((one_minus_ndotv - 0.1) * 1.2903226, 0.0, 1.0);
        let rim_hair_f = clamp((0.2 + gloss_sum * 0.2) * rim_up * rim_fresnel_hair * ao_sq, 0.0, 1.0) * rim_back;
        let rim_hair = mix(lit_srgb, eff_light_no_lift * (vec3<f32>(0.75) + 0.5 * hair_tint) * rim_scale, rim_hair_f);
        lit_srgb = mix(rim_skin, rim_hair, hair_w) + hair_spec * hair_w;

        let sky_gloss = clamp(mix(gloss.rgb, gloss.rgb * gloss.rgb * 0.25, hair_w), vec3<f32>(0.0), vec3<f32>(1.0)) * ao_sq;
#endif
        let VR = reflect(-V, N);
        let sky_y = normalize(VR).y * 0.5 + 0.5;
        let sky_power = gloss.a * 16.0 + 3.0;
        let gloss_att = 1.0 - dot(sky_gloss, vec3<f32>(0.4, 0.5, 0.1)) * 0.6;
        lit_srgb = lit_srgb + base_light * gloss_att * sky_gloss * pow(abs(sky_y), sky_power) * sky_refl_scale;
#ifdef SWTOR_WORLD_ENVMAP
        // A creature keeps half of the reflection's own colour in shadow.
        lit_srgb = lit_srgb + reflected.rgb
            * mix(base_light, vec3<f32>(1.0), max(shadow_term, 0.5));
#endif
    } else {
        lit_srgb = diffuse_srgb * max(ambient_srgb, vec3<f32>(0.25)) * ao;
    }

    let geom_N = normalize(pbr_input.world_normal);
    swtor_set_local_specular_aa(N);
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
                lit_srgb = lit_srgb + swtor_eval_uber_local_light_one(
                    pbr_input, N, geom_N, V, diffuse_srgb, gloss, view_z,
                    64.0, false, SWTOR_SURFACE_CHARACTER, lamp_ao,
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
    let out_alpha = swtor_output_bloom_alpha(
        pbr_input.material.flags,
        pbr_input.material.base_color.a,
        spec_bloom,
        emissive_mask * emissive_atten,
        swtor_lighting_texels,
        vec2<f32>(1.0, 0.0),
        1.0,
    );
    out.color = vec4<f32>(
        swtor_srgb_to_linear(final_srgb),
        out_alpha,
    );
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
