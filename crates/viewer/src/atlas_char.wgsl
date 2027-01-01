// Character atlas and high-quality character shader implementing `AtlasBody`,
// `AtlasHead`, and `HighQualityCharacter` with `#usesFur` and `*_fade` player
// dissolve support.

#import viewer::swtor_tex::{tex_level, tex_sample}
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
    swtor_set_local_specular_aa,
    swtor_read_bloom_params,
    swtor_set_character_room,
    SWTOR_MIN_RETURN_COLOR,
    SwtorCssLight,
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
    swtor_eval_garment_css_lighting,
    swtor_eval_skin_local_light_one,
    swtor_eval_hair_local_light_one,
    swtor_eval_garment_local_light_one,
    swtor_eval_eye_local_light_one,
    swtor_primary_dir_light_index,
    swtor_apply_character_fog,
    swtor_output_bloom_alpha,
    swtor_spec_bloom,
    swtor_player_dissolve_should_discard,
    swtor_fur_sheen,
    swtor_sample_ssao,
    swtor_char_ao,
    swtor_char_ao_brightness,
    swtor_sample_envmap_reflection,
    swtor_blend_envmap,
}
#endif

struct AtlasCharUniform {
    mode: u32,
    flags: u32,
    region_param: f32,
    skin_detail_smoothing: f32,
    flush_tone: vec4<f32>,
    wrinkle_params: vec4<f32>,
    wrinkle_mult1: vec4<f32>,
    wrinkle_mult2: vec4<f32>,
    scroll_params: vec4<f32>,
    reflection_params: vec4<f32>,
}

#ifdef BINDLESS
#import bevy_pbr::mesh_bindings::mesh
struct AtlasCharIndices {
    material: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
    rotation_map_texture: u32,
    rotation_map_sampler: u32,
    gloss_map_texture: u32,
    gloss_map_sampler: u32,
    direction_map_texture: u32,
    direction_map_sampler: u32,
    palette_mask_texture: u32,
    palette_mask_sampler: u32,
    wrinkle_map_texture: u32,
    wrinkle_map_sampler: u32,
    wrinkle_mask_texture: u32,
    wrinkle_mask_sampler: u32,
    animated_texture: u32,
    animated_sampler: u32,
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
var<storage> atlas_indices: array<AtlasCharIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(131)
var<storage> atlas_materials: array<AtlasCharUniform>;
var<private> atlas_ext: AtlasCharUniform;
var<private> ramp_texture: u32;
var<private> ramp_sampler: u32;
var<private> rotation_map_texture: u32;
var<private> rotation_map_sampler: u32;
var<private> gloss_map_texture: u32;
var<private> gloss_map_sampler: u32;
var<private> direction_map_texture: u32;
var<private> direction_map_sampler: u32;
var<private> palette_mask_texture: u32;
var<private> palette_mask_sampler: u32;
var<private> wrinkle_map_texture: u32;
var<private> wrinkle_map_sampler: u32;
var<private> wrinkle_mask_texture: u32;
var<private> wrinkle_mask_sampler: u32;
var<private> animated_texture: u32;
var<private> animated_sampler: u32;
var<private> swtor_lighting_texels: u32;
var<private> swtor_cloud_texture: u32;
var<private> swtor_cloud_sampler: u32;
var<private> swtor_cloud_mask_texture: u32;
var<private> swtor_local_lights: u32;
var<private> swtor_gobo_atlas_texture: u32;
var<private> swtor_falloff_ramp_texture: u32;

fn bind_atlas_material(slot: u32) {
    let idx = atlas_indices[slot];
    atlas_ext = atlas_materials[idx.material];
    ramp_texture = idx.ramp_texture;
    ramp_sampler = idx.ramp_sampler;
    rotation_map_texture = idx.rotation_map_texture;
    rotation_map_sampler = idx.rotation_map_sampler;
    gloss_map_texture = idx.gloss_map_texture;
    gloss_map_sampler = idx.gloss_map_sampler;
    direction_map_texture = idx.direction_map_texture;
    direction_map_sampler = idx.direction_map_sampler;
    palette_mask_texture = idx.palette_mask_texture;
    palette_mask_sampler = idx.palette_mask_sampler;
    wrinkle_map_texture = idx.wrinkle_map_texture;
    wrinkle_map_sampler = idx.wrinkle_map_sampler;
    wrinkle_mask_texture = idx.wrinkle_mask_texture;
    wrinkle_mask_sampler = idx.wrinkle_mask_sampler;
    animated_texture = idx.animated_texture;
    animated_sampler = idx.animated_sampler;
    swtor_lighting_texels = idx.swtor_lighting_texels;
    swtor_cloud_texture = idx.swtor_cloud_texture;
    swtor_cloud_sampler = idx.swtor_cloud_sampler;
    swtor_cloud_mask_texture = idx.swtor_cloud_mask_texture;
    swtor_local_lights = idx.swtor_local_lights;
    swtor_gobo_atlas_texture = idx.swtor_gobo_atlas_texture;
    swtor_falloff_ramp_texture = idx.swtor_falloff_ramp_texture;
}
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> atlas_ext: AtlasCharUniform;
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
@group(#{MATERIAL_BIND_GROUP}) @binding(107)
var direction_map_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(108)
var direction_map_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(109)
var palette_mask_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(110)
var palette_mask_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(111)
var wrinkle_map_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(112)
var wrinkle_map_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(113)
var wrinkle_mask_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(114)
var wrinkle_mask_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(115)
var animated_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(116)
var animated_sampler: sampler;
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
#ifdef BINDLESS
    bind_atlas_material(slot);
#endif
    let in = vertex_output;
    let geom_N = normalize(pbr_functions::prepare_world_normal(in.world_normal, false, is_front));
    var pbr_input = pbr_input_from_material_slot(in, is_front, slot);
    // The atlas shaders keep the tangent normal's Y in the diffuse's alpha, and
    // `HighQualityCharacter` keeps its reflection weight there. The alpha test
    // overwrites it on an opaque surface.
    let diffuse_a = pbr_input.material.base_color.a;
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);

#ifdef PREPASS_PIPELINE
    return deferred_output(in, pbr_input);
#else
#ifdef PLAYER_DISSOLVE
    if swtor_player_dissolve_should_discard(pbr_input.frag_coord.xy, atlas_ext.wrinkle_params.w) {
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

    let diffuse_srgb = pbr_input.material.base_color.rgb;
    let V = normalize(pbr_input.V);

    var gloss: vec4<f32>;
    var rot_sample = vec4<f32>(0.0, 0.5, 0.5, 0.5);
    var mask_sample = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    var N = normalize(pbr_input.N);
    var N_eye_inv = N;
    var eye_iris_mask: f32 = 0.0;

    let has_rot = (atlas_ext.flags & 1u) != 0u;
    let has_gloss = (atlas_ext.flags & 2u) != 0u;
    let has_dir = (atlas_ext.flags & 4u) != 0u;
    let has_mask = (atlas_ext.flags & 8u) != 0u;
    let has_wrinkles = (atlas_ext.flags & 16u) != 0u;
    let has_anim = (atlas_ext.flags & 32u) != 0u;

#ifdef VERTEX_UVS
    if has_gloss {
        gloss = tex_sample(gloss_map_texture, gloss_map_sampler, in.uv);
    } else {
        gloss = swtor_extract_gloss(pbr_input);
    }
    if has_rot {
        rot_sample = tex_sample(rotation_map_texture, rotation_map_sampler, in.uv);
    }
    if has_mask {
        mask_sample = tex_sample(palette_mask_texture, palette_mask_sampler, in.uv);
    }

    let tbn = cotangent_frame(geom_N, pbr_input.world_position.xyz, in.uv);
#ifdef HQ_CHAR
    if has_rot {
        // `HighQualityCharacter`: unpacks `rotationMap1.ag` and adds animated wrinkles.
        let opacity = 1.0 - rot_sample.r;
        if opacity < atlas_ext.wrinkle_params.z {
            discard;
        }
        var nx = rot_sample.a * 2.0 - 1.0;
        var ny = rot_sample.g * 2.0 - 1.0;
        let nz = sqrt(max(1.0 - nx * nx - ny * ny, 0.0));
#ifndef MINSPEC
        // The reduced shader draws no animated wrinkles.
        if has_wrinkles && mask_sample.g > 0.0 {
#ifdef VERTEX_UVS_B
            let w_uv = in.uv_b;
#else
            let w_uv = in.uv;
#endif
            let w_map = tex_sample(wrinkle_map_texture, wrinkle_map_sampler, w_uv) * 2.0 - vec4<f32>(1.0);
            let w_mask = tex_sample(wrinkle_mask_texture, wrinkle_mask_sampler, w_uv);
            let pos_mask = clamp((w_mask - vec4<f32>(0.517742)) * 2.07358, vec4<f32>(0.0), vec4<f32>(1.0));
            let neg_mask = clamp((vec4<f32>(0.451613) - w_mask) * 2.21429, vec4<f32>(0.0), vec4<f32>(1.0));
            let w_vec = pos_mask * atlas_ext.wrinkle_mult1 + neg_mask * atlas_ext.wrinkle_mult2;
            let w_sum = w_vec.x + w_vec.y + w_vec.z + w_vec.w;
            let w_xy = (w_map.xy * clamp(w_sum, 0.0, 1.0) + w_map.zw * clamp(-w_sum, 0.0, 1.0))
                * atlas_ext.wrinkle_params.x
                * select(0.0, 1.0, mask_sample.g > 0.0);
            nx = nx + w_xy.x;
            ny = ny + w_xy.y;
        }
#endif
        N = normalize(tbn * normalize(vec3<f32>(nx, -ny, nz)));
    }
#else
    // `AtlasBody` and `AtlasHead` pack tangent normal X in `rotationMap1.a`
    // and tangent normal Y in `diffuseMap.a`, with opacity in `rotationMap1.r`.
    if has_rot {
        let opacity = clamp((1.0 - rot_sample.r) * 2.0, 0.0, 1.0);
        if opacity < 0.5 {
            discard;
        }
        let nx = rot_sample.a * 2.0 - 1.0;
        let ny = diffuse_a * 2.0 - 1.0;
        let nz = sqrt(max(1.0 - nx * nx - ny * ny, 0.0));
#ifdef ATLAS_HEAD
        let smooth_k = clamp(1.0 - atlas_ext.skin_detail_smoothing, 0.0, 1.0);
#else
        let smooth_k = 1.0;
#endif
        let n_ts = normalize(vec3<f32>(nx * smooth_k, -ny * smooth_k, nz));
        N = normalize(tbn * n_ts);
        let n_ts_inv = normalize(vec3<f32>(-nx, ny, nz));
        N_eye_inv = normalize(tbn * n_ts_inv);
        eye_iris_mask = clamp((abs(nx) + abs(ny)) * 10.0, 0.0, 1.0);
    }
#endif
#else
    gloss = swtor_extract_gloss(pbr_input);
#endif

#ifdef USES_FUR
    gloss.a = gloss.a * 0.5;
#endif

    let flush_tone = atlas_ext.flush_tone.rgb;
    let flesh_brightness = atlas_ext.flush_tone.w;
    let rim_light_fade = atlas_ext.wrinkle_params.y;

    let room_params = swtor_read_room_params(swtor_lighting_texels);
    let rim_scale = select(1.0, room_params.x, room_params.w > 0.5);
    let sky_refl_scale = select(0.35, room_params.y, room_params.w > 0.5);
    // The game's character ambient-occlusion curve. The cutscene key and
    // ambient are scaled by `0.25 + 0.75 * ao`.
    let ao = swtor_char_ao(swtor_sample_ssao(pbr_input.frag_coord.xy));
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

    // Region weights derived from `rotationMap1.b` thresholds (`0.451613`, `0.483871`, `0.517742`),
    // `region_param`, or `paletteMaskMap` depending on the active shader mode.
    var skin_w: f32 = 0.0;
    var hair_w: f32 = 0.0;
    var eye_w: f32 = 0.0;
    var garment_w: f32 = 0.0;
    var rim_suppress: f32 = 1.0;
    var emissive_mask: f32 = 0.0;

#ifdef HQ_CHAR
    // `HighQualityCharacter`: `paletteMask.r` suppresses rim, `.g` = skin, `.b` = hair.
    rim_suppress = clamp(1.0 - mask_sample.r, 0.0, 1.0);
    skin_w = clamp(mask_sample.g, 0.0, 1.0);
    hair_w = clamp(mask_sample.b, 0.0, 1.0);
    garment_w = max(1.0 - clamp(skin_w + hair_w, 0.0, 1.0), 0.0);
#else
#ifdef ATLAS_HEAD
    // `AtlasHead`: `region_param > 0.75` = eye, `> 0.25` or `rot.b < 0.451613` = hair, else skin.
    if atlas_ext.region_param > 0.75 {
        eye_w = 1.0;
    } else {
        let hair_region = select(0.0, 1.0, atlas_ext.region_param > 0.25);
        let hair_band = clamp((0.451613 - rot_sample.b) * 2.21429, 0.0, 1.0);
        hair_w = clamp(hair_region + hair_band * (1.0 - hair_region), 0.0, 1.0);
        skin_w = max(1.0 - hair_w, 0.0);
    }
#else
    // `AtlasBody`: `rot.b` routes hair, skin, garment, and emissive regions.
    let is_garment = clamp(floor(atlas_ext.region_param + 0.5), 0.0, 1.0);
    let hair_hi = clamp((rot_sample.b - 0.517742) * 2.07358, 0.0, 1.0);
    let hair_lo = clamp((0.451613 - rot_sample.b) * 2.21429, 0.0, 1.0);
    let non_skin_band = clamp(hair_hi + hair_lo, 0.0, 1.0);
    garment_w = is_garment;
    hair_w = clamp(non_skin_band * (1.0 - garment_w), 0.0, 1.0);
    skin_w = max((1.0 - non_skin_band) * (1.0 - garment_w), 0.0);
    emissive_mask = select(0.0, non_skin_band, rot_sample.b > 0.483871 && garment_w > 0.5);
#endif
#endif

    var lit_srgb = vec3<f32>(0.0);
    var spec_bloom: f32 = 0.0;
    if n_dir > 0u {
        let key_idx = swtor_primary_dir_light_index(n_dir);
        let key = &view_bindings::lights.directional_lights[key_idx];
        let global_shadows = ((*key).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
        let resolved = swtor_resolve_character_light(swtor_lighting_texels, normalize((*key).direction_to_light), global_shadows);
        let L = resolved.xyz;
        let ndotl_raw = dot(N, L);
        let geom_ndotl = dot(geom_N, L);
        let ndotv = dot(N, V);
        let ndotl_gate = select(ndotl_raw, -ndotl_raw, eye_w > 0.5);
        let shadow_gate = clamp((ndotl_gate + 0.5) * 6.0, 0.0, 1.0);
        var shadow_vis: f32 = 1.0;
        let disable_self = (atlas_ext.flags & (1u << 16u)) != 0u;
        let shadow_id = (atlas_ext.flags >> 17u) & 0x7fffu;
        if (pbr_input.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u && resolved.w > 0.5
            && shadow_gate > 0.0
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
        let eff_ambient = select(ambient_srgb * ao, vec3<f32>(0.0), room_params.w > 0.5);

        if eye_w > 0.5 {
            // `AtlasHead` Eye branch: dual-normal convex/concave iris + corneal glint.
            let ndotl_inv = dot(N_eye_inv, L);
            let ndotl_eye = mix(ndotl_inv, ndotl_inv * 0.5 + 0.5, 0.35);
            let ndotl_fwd_w = mix(ndotl_raw, ndotl_raw * 0.5 + 0.5, 0.35);
            let term = clamp((ndotl_eye + 0.1) * 6.0, 0.0, 1.0);
            let shadow_term = shadow_vis * term * cloud_shadow;
            let ramp_col = swtor_sample_ramp(ramp_texture, ramp_sampler, ndotl_eye, shadow_term * ao)
            * swtor_char_ao_brightness(ndotl_eye, ao, shadow_term);
            let light_boost = shadow_term * 0.15 * clamp(ndotl_eye, 0.0, 1.0) + 0.925;
            let base_light = ramp_col * light_boost * key_col;
            let css = swtor_eval_css_lighting(swtor_lighting_texels, N, false);
            // Eye omits `cssKeyLight` and includes `cssAmbient` in both diffuse and specular light.
            let eff_eye_light = base_light * css.base_weight + css.amb_rgb * css_ao;
            let diff_light = eff_eye_light + vec3<f32>(0.3) + eff_ambient;
            let spec_light = eff_eye_light + vec3<f32>(0.2);

#ifdef USE_ENVMAP
            // The eyes reflect by half of the rotation map's green channel.
            let env_mask = clamp(rot_sample.g * 0.5, 0.0, 1.0);
            let env_sample = swtor_sample_envmap_reflection(N, V, gloss, env_mask, atlas_ext.reflection_params);
#else
            let env_sample = vec4<f32>(0.0, 0.0, 0.0, 1.0);
#endif
            let r_iris = reflect(-N, N_eye_inv);
#ifdef MINSPEC
            // The reduced shader does not shape the highlight by the iris, and
            // it has no corneal glint.
            let iris_gain = 1.0;
            let cornea_spec = vec3<f32>(0.0);
#else
            let iris_gain = eye_iris_mask * 2.5 + 0.5;
            let l_cornea = normalize(V * 0.6 + L * vec3<f32>(0.4, 0.2, 0.4));
            let r_cornea = reflect(-l_cornea, N);
            let cornea_spec = vec3<f32>(pow(clamp(dot(r_cornea, V), 0.0, 1.0), 25.0)
                * (eye_iris_mask * 1.25)
                * clamp(ndotl_fwd_w * 6.0, 0.0, 1.0)
                * ao);
#endif
            let iris_spec = pow(clamp(dot(r_iris, V), 0.0, 1.0), 9.0)
                * diffuse_srgb * (gloss.rgb * ao) * 1.2 * iris_gain
                * clamp(ndotl_eye * 6.0, 0.0, 1.0);
            lit_srgb = (diffuse_srgb * env_sample.w) * diff_light
                + spec_light * (iris_spec + cornea_spec)
                + env_sample.rgb;
        } else {
            // Blended skin / hair / garment lighting across `AtlasBody`, `AtlasHead`, `HighQualityCharacter`.
            let hair_wrap = mix(
                (0.5 - 0.5 * ndotl_raw) * 0.65 + ndotl_raw,
                ndotl_raw,
                clamp(-ndotl_raw, 0.0, 1.0) * 0.5,
            );
            let skin_wrap = ndotl_raw + (0.5 - 0.5 * ndotl_raw) * 0.35 * (1.0 - garment_w);
            let ndotl = mix(skin_wrap, hair_wrap, hair_w);
            let geom_w = mix(geom_ndotl, geom_ndotl * 0.5 + 0.5, skin_w);

            let term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
            let shadow_raw = shadow_vis * term * cloud_shadow;
            let shadow_term = clamp(shadow_raw + (1.0 - garment_w) * 0.15, 0.0, 1.0);

            var ramp_col = swtor_sample_ramp(ramp_texture, ramp_sampler, ndotl, shadow_term * ao)
                * swtor_char_ao_brightness(ndotl, ao, shadow_raw);
            let light_boost = shadow_term * 0.15 * clamp(ndotl, 0.0, 1.0) + 0.925;
            var base_ramp = ramp_col * light_boost;

            // The reduced shader takes the one ramp tap above for skin too.
#ifndef MINSPEC
#ifdef HQ_CHAR
            // `HighQualityCharacter` 3-tap RGB subsurface scatter on skin regions.
            if skin_w > 0.01 {
                let geom_s = clamp((geom_ndotl * 0.75 + 0.25) * 0.865 + 0.135, 0.0, 1.0);
                let ndotl_s = clamp((ndotl_raw * 0.75 + 0.25) * 0.9477 + 0.0523, 0.0, 1.0);
                let sc_r = mix(ndotl_s, geom_s, 0.54);
                let sc_gb = min(mix(ndotl_s, geom_s, 0.21), sc_r + 0.03);
                let sc_t = clamp(clamp(ndotl_raw + 0.85, 0.0, 1.0) + 0.5, 0.0, 1.0);
                let u_r = mix(ndotl_raw, sc_r, sc_t);
                let u_gb = mix(ndotl_raw, sc_gb, sc_t);
                let r_r = swtor_sample_ramp(ramp_texture, ramp_sampler, u_r, shadow_term * ao).r
                    * swtor_char_ao_brightness(u_r, ao, shadow_raw)
                    * (shadow_term * 0.15 * clamp(u_r, 0.0, 1.0) + 0.925);
                let r_gb = swtor_sample_ramp(ramp_texture, ramp_sampler, u_gb, shadow_term * ao).gb
                    * swtor_char_ao_brightness(u_gb, ao, shadow_raw)
                    * (shadow_term * 0.15 * clamp(u_gb, 0.0, 1.0) + 0.925);
                base_ramp = mix(base_ramp, vec3<f32>(r_r, r_gb.x, r_gb.y), skin_w);
            }
#else
            if skin_w > 0.01 {
                // `AtlasBody` / `AtlasHead` back-facing ambient subsurface wrap ramp.
                let wrap_u = ndotl_raw + (0.5 - 0.5 * ndotl_raw) * 0.35;
                // With occlusion this is `0.925` times the tap's brightness
                // factor, which is `0.97125` when occlusion is off.
                let wrap_col = swtor_sample_ramp(ramp_texture, ramp_sampler, wrap_u, 0.0)
                    * (swtor_char_ao_brightness(wrap_u, ao, 0.0) * 0.925);
                base_ramp = mix(base_ramp, wrap_col, skin_w * clamp(-0.25 * ndotl_raw, 0.0, 1.0));
            }
#endif
#endif

            // Garment forward + backward `pow(7)` metallic sheen modulation.
            var sheen_mod: f32 = 1.0;
            let metallic = clamp(pbr_input.material.metallic, 0.0, 1.0);
            if garment_w > 0.01 {
                let h_fwd = normalize(L + V);
                let h_back = normalize(V - L);
                let s_fwd = clamp(pow(abs(dot(N, h_fwd)), 7.0), 0.0, 1.0) * clamp(ndotl * 4.0, 0.0, 1.0);
                let s_back = clamp(pow(abs(dot(N, h_back)), 7.0), 0.0, 1.0) * clamp(-ndotl * 4.0, 0.0, 1.0);
                let s_comb = mix(s_back, s_fwd, clamp((ndotl + 0.125) * 4.0, 0.0, 1.0));
                let band1 = clamp((metallic - 0.333) * 3.0, 0.0, 1.0);
                let band2 = clamp((metallic - 0.666) * 3.0, 0.0, 1.0);
                let lit_m = mix(mix(1.0, mix(0.85, 1.0, s_comb), band1), mix(0.5, 1.0, s_comb), band2);
                let dark_m = mix(mix(1.0, 0.85, band1), 0.5, band2);
                sheen_mod = mix(1.0, mix(dark_m, lit_m, clamp(ndotl * 2.0, 0.0, 1.0)), garment_w);
            }

#ifdef USE_ENVMAP
            // The room's reflection is drawn only when `UsesReflection` is set.
#ifdef HQ_CHAR
            // `HighQualityCharacter` weighs it by the diffuse's own alpha on
            // the whole surface.
            let env_mask = clamp(diffuse_a, 0.0, 1.0);
#else
            // The atlas shaders keep the tangent normal's Y in the diffuse's
            // alpha, so they weigh the reflection by the rotation map's green
            // channel instead.
#ifdef ATLAS_HEAD
            let env_mask = clamp(rot_sample.g, 0.0, 1.0);
#else
            // `AtlasBody` reflects on clothing only. It weighs the reflection
            // by the material's intensity here and again in the reflection.
            let env_mask = clamp(rot_sample.g, 0.0, 1.0)
                * garment_w
                * clamp(atlas_ext.reflection_params.x, 0.0, 1.0);
#endif
#endif
            let env_sample = swtor_sample_envmap_reflection(N, V, gloss, env_mask, atlas_ext.reflection_params);
#else
            let env_sample = vec4<f32>(0.0, 0.0, 0.0, 1.0);
#endif
            let shaded_diffuse = diffuse_srgb * env_sample.w;

            let base_light = base_ramp * sheen_mod * key_col;
            let shadow_lift = clamp(0.35 - ndotl, 0.0, 1.0) * 0.1125;
            var css: SwtorCssLight;
            if garment_w > 0.5 {
                css = swtor_eval_garment_css_lighting(swtor_lighting_texels, N, V, metallic);
            } else {
                css = swtor_eval_css_lighting(swtor_lighting_texels, N, skin_w > 0.5 || hair_w > 0.5);
            }
            let eff_light_no_lift = base_light * css.base_weight + css.key_rgb * css_ao;
            let eff_light = eff_light_no_lift + vec3<f32>(shadow_lift);

            // Skin specular scaling (`0.625` on skin, `1.0` otherwise), modulated by SSAO.
            let spec_gloss = gloss.rgb * (1.0 - skin_w * 0.375);
            let spec_shadow = clamp(shadow_raw * 2.0 + 0.333, 0.0, 1.0) * ao;
            let R = reflect(-L, N);
            let rdotv = clamp(dot(R, V), 0.0, 1.0);
            let spec_pow = pow(rdotv, gloss.a * 64.0 + 1.0);
            let phong_spec = (spec_shadow * spec_gloss) * spec_pow * clamp(ndotl * 6.0, 0.0, 1.0);
            spec_bloom = swtor_spec_bloom(vec3<f32>(1.0), spec_gloss, shadow_raw, spec_pow, swtor_read_bloom_params(swtor_lighting_texels).zw);

            var hair_spec = phong_spec;
            let hair_tint = normalize(diffuse_srgb + vec3<f32>(0.05));
            if has_dir && hair_w > 0.01 {
                let dir_uv = vec2<f32>(clamp(ndotl_raw, 0.0, 1.0), clamp(ndotv, 0.0, 1.0));
                let dir_s = tex_level(direction_map_texture, direction_map_sampler, dir_uv, 0.0).rgb;
#ifdef MINSPEC
                hair_spec = dir_s * gloss.rgb * ao;
#else
                let dir_hi = clamp(clamp(dir_s * dir_s - vec3<f32>(0.025), vec3<f32>(0.0), vec3<f32>(1.0)) * 3.0, vec3<f32>(0.0), vec3<f32>(1.0));
                let dir_soft = clamp((hair_tint + gloss.rgb) * dir_s * 0.3333, vec3<f32>(0.0), vec3<f32>(1.0));
                hair_spec = (dir_hi * gloss.rgb + dir_soft) * ao;
#endif
            }
            let spec = mix(phong_spec, hair_spec, hair_w);

            // Skin `fleshBrightness * flushTone` velvet flush.
            var flush_velvet = clamp((geom_w - 0.27) * 3.0, 0.0, 1.0)
                * flesh_brightness * flush_tone * diffuse_srgb * skin_w;
#ifdef MINSPEC
#ifndef ATLAS_HEAD
            // Of the reduced shaders only `AtlasHead` keeps this flush.
            flush_velvet = vec3<f32>(0.0);
#endif
#endif

            lit_srgb = clamp(
                (shaded_diffuse + flush_velvet + spec) * eff_light + shaded_diffuse * (eff_ambient + css.amb_rgb * css_ao),
                vec3<f32>(0.0),
                vec3<f32>(1.0),
            );

#ifdef USES_FUR
            lit_srgb = clamp(lit_srgb + swtor_fur_sheen(N, V, ndotl, shaded_diffuse) * eff_light, vec3<f32>(0.0), vec3<f32>(1.0));
#endif

            // Character rim light (`lerp(0.2, 0.4, clamp(gloss_sum, 0, 0.35))` = `0.2 + 0.2 * gloss_sum`
            // at `rimLightFade = 0`), selecting hair / garment / skin Fresnel curves per region.
            let gloss_sum = clamp(dot(gloss.rgb, vec3<f32>(1.0)), 0.0, 0.35);
            let rim_up = clamp(N.y + 1.0, 0.0, 1.0);
            let one_minus_ndotv = clamp(1.0 - ndotv, 0.0, 1.0);
            let rim_fresnel_skin = clamp((one_minus_ndotv - 0.35) * 1.90476, 0.0, 1.0);
            let rim_fresnel_garment = clamp((one_minus_ndotv - 0.25) * 1.6, 0.0, 1.0);
            let rim_fresnel_hair = clamp((one_minus_ndotv - 0.1) * 1.2903226, 0.0, 1.0);
            let rim_fresnel = mix(mix(rim_fresnel_skin, rim_fresnel_garment, garment_w), rim_fresnel_hair, hair_w);
            let rim_back = clamp(clamp(-ndotl * 4.0, 0.0, 1.0) + 0.5, 0.0, 1.0);
            let rim_base_w = 0.2 + gloss_sum * (0.2 + 0.075 * rim_light_fade);
            let rim_factor = clamp(rim_base_w * rim_up * rim_fresnel * rim_suppress * ao_sq, 0.0, 1.0) * rim_back;
#ifdef MINSPEC
            // The reduced shader does not tint the rim by the hair colour.
            let rim_col = eff_light_no_lift * rim_scale;
#else
            let rim_col = mix(eff_light_no_lift, eff_light_no_lift * (vec3<f32>(0.75) + 0.5 * hair_tint), hair_w) * rim_scale;
#endif
            lit_srgb = mix(lit_srgb, rim_col, rim_factor);

#ifdef USE_ENVMAP
            // Cubemap `#envmap` reflection blend.
            lit_srgb = lit_srgb + swtor_blend_envmap(env_sample.rgb, eff_light_no_lift, shadow_raw);
#endif

            // Hemisphere sky reflection (`gloss^2 * 0.25` on hair), modulated by `ao * ao`.
            let sky_gloss = clamp(mix(spec_gloss, gloss.rgb * gloss.rgb * 0.25, hair_w), vec3<f32>(0.0), vec3<f32>(1.0)) * ao_sq;
            let VR = reflect(-V, N);
            let sky_y = normalize(VR).y * 0.5 + 0.5;
            let sky_power = gloss.a * 16.0 + 3.0;
            let gloss_att = 1.0 - dot(sky_gloss, vec3<f32>(0.4, 0.5, 0.1)) * 0.6;
            lit_srgb = lit_srgb + base_light * gloss_att * sky_gloss * pow(abs(sky_y), sky_power) * sky_refl_scale;
        }
    } else {
        lit_srgb = diffuse_srgb * max(ambient_srgb, vec3<f32>(0.25)) * ao;
    }

    swtor_set_local_specular_aa(N);
    swtor_set_character_room(swtor_lighting_texels);
    let cell = swtor_light_cell(
        swtor_local_lights, pbr_input.world_position.xyz, pbr_input.frag_coord.xy,
    );
    loop {
        let now = one_at_a_time(cell);
        if now == cell {
            let count = swtor_cell_count(swtor_local_lights, now);
            if eye_w > 0.5 {
                for (var ci: u32 = 0u; ci < count; ci = ci + 1u) {
                    let li = swtor_cell_light(swtor_local_lights, now, ci);
                    if !swtor_listed_light_reaches(
                        swtor_local_lights, li, pbr_input.world_position.xyz, SWTOR_SURFACE_CHARACTER,
                    ) {
                        continue;
                    }
                    lit_srgb = lit_srgb + swtor_eval_eye_local_light_one(
                        pbr_input, N, N_eye_inv, geom_N, V, diffuse_srgb, gloss.rgb, eye_iris_mask, view_z,
                        swtor_listed_light(swtor_local_lights, li), swtor_gobo_atlas_texture, swtor_falloff_ramp_texture, ramp_sampler,
                    );
                }
            } else if skin_w > 0.5 {
                for (var ci: u32 = 0u; ci < count; ci = ci + 1u) {
                    let li = swtor_cell_light(swtor_local_lights, now, ci);
                    if !swtor_listed_light_reaches(
                        swtor_local_lights, li, pbr_input.world_position.xyz, SWTOR_SURFACE_CHARACTER,
                    ) {
                        continue;
                    }
                    lit_srgb = lit_srgb + swtor_eval_skin_local_light_one(
                        pbr_input, N, geom_N, V, diffuse_srgb, diffuse_srgb,
                        flush_tone, vec3<f32>(1.0), flesh_brightness, gloss, view_z,
                        swtor_listed_light(swtor_local_lights, li), swtor_gobo_atlas_texture, swtor_falloff_ramp_texture, ramp_sampler,
                    );
                }
            } else if hair_w > 0.5 {
                let hair_tint_loc = normalize(diffuse_srgb + vec3<f32>(0.05));
                for (var ci: u32 = 0u; ci < count; ci = ci + 1u) {
                    let li = swtor_cell_light(swtor_local_lights, now, ci);
                    if !swtor_listed_light_reaches(
                        swtor_local_lights, li, pbr_input.world_position.xyz, SWTOR_SURFACE_CHARACTER,
                    ) {
                        continue;
                    }
                    lit_srgb = lit_srgb + swtor_eval_hair_local_light_one(
                        pbr_input, N, geom_N, V, diffuse_srgb, hair_tint_loc, gloss,
                        mask_sample.b, has_dir, direction_map_texture, direction_map_sampler, view_z,
                        swtor_listed_light(swtor_local_lights, li), swtor_gobo_atlas_texture, swtor_falloff_ramp_texture, ramp_sampler,
                    );
                }
            } else {
                let metallic_loc = clamp(pbr_input.material.metallic, 0.0, 1.0);
                for (var ci: u32 = 0u; ci < count; ci = ci + 1u) {
                    let li = swtor_cell_light(swtor_local_lights, now, ci);
                    if !swtor_listed_light_reaches(
                        swtor_local_lights, li, pbr_input.world_position.xyz, SWTOR_SURFACE_CHARACTER,
                    ) {
                        continue;
                    }
                    lit_srgb = lit_srgb + swtor_eval_garment_local_light_one(
                        pbr_input, N, geom_N, V, diffuse_srgb, gloss, metallic_loc, view_z,
                        swtor_listed_light(swtor_local_lights, li), swtor_gobo_atlas_texture, swtor_falloff_ramp_texture, ramp_sampler,
                    );
                }
            }
            break;
        }
    }

    let emissive_srgb = pbr_input.material.emissive.rgb;
    let diff_max = max(diffuse_srgb.r, max(diffuse_srgb.g, diffuse_srgb.b));
    let emis_max = max(emissive_srgb.r, max(emissive_srgb.g, emissive_srgb.b));
    let auto_emissive_mask = select(0.0, clamp(emis_max / max(diff_max, 0.001), 0.0, 1.0), emis_max > 0.0001);
    let eff_emissive_mask = max(emissive_mask, auto_emissive_mask);
    lit_srgb = lit_srgb * (1.0 - eff_emissive_mask);

    let fogged = swtor_apply_character_fog(lit_srgb, pbr_input.world_position.xyz, swtor_lighting_texels);
    let emissive_atten = clamp(1.4 - fogged.w, 0.0, 1.0);
    var final_srgb = clamp(fogged.rgb + SWTOR_MIN_RETURN_COLOR, vec3<f32>(0.0), vec3<f32>(1.0))
        + emissive_srgb * emissive_atten;

#ifdef VERTEX_UVS
    // `AtlasBody` scrolling animatedTexture1 overlay on emissive regions.
    if has_anim && eff_emissive_mask * emissive_atten > 0.00784314 {
        let t = view_bindings::globals.time;
        let anim_uv = in.uv + atlas_ext.scroll_params.xy * t + vec2<f32>(atlas_ext.scroll_params.z, 0.0);
        let anim = tex_sample(animated_texture, animated_sampler, anim_uv);
        let anim_w = eff_emissive_mask * emissive_atten * anim.a;
        final_srgb = clamp(final_srgb + (anim.rgb - vec3<f32>(0.5)) * anim_w, vec3<f32>(0.0), vec3<f32>(1.0));
    }
#endif

    let out_alpha = swtor_output_bloom_alpha(
        pbr_input.material.flags,
        pbr_input.material.base_color.a,
        spec_bloom,
        eff_emissive_mask * emissive_atten,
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
