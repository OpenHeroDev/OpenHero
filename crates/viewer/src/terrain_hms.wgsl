// Multi-layer outdoor terrain material extension (`HMS Uber`) for OpenHero.
//
// Blends up to three area `.emt` environment layers over `.hms` heightfield
// tiles: flat ground (base_color_texture + normal_map_texture), a macro
// ground accent layer to break up repetition, and a cliff/rock layer blended
// automatically onto steep slopes.

#import bevy_pbr::{
    pbr_fragment::pbr_input_from_material_slot,
    pbr_functions::alpha_discard,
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
    mesh_view_bindings as view_bindings,
    pbr_functions::main_pass_post_lighting_processing,
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
}
#import viewer::swtor_lighting::{
    swtor_linear_to_srgb,
    swtor_prepare_fog,
    swtor_set_bloom_numbers,
    swtor_set_sun_mask,
    swtor_world_alpha,
    swtor_world_sun_mask,
}
#import viewer::swtor_terrain_lighting::apply_swtor_terrain_lighting
#import viewer::swtor_char_lighting::{
    SWTOR_SURFACE_HEIGHTMAP,
    swtor_eval_uber_local_light_one,
    swtor_cell_count,
    swtor_cell_light,
    swtor_light_cell,
    swtor_listed_light,
    swtor_listed_light_reaches,
    swtor_set_surface_room,
    swtor_set_local_specular_aa,
}
#import viewer::swtor_tex::tex_sample
#ifdef BINDLESS
#import bevy_pbr::mesh_bindings::mesh
#endif
#endif

struct HmsTerrainUniform {
    slope_min: f32,
    slope_max: f32,
    macro_scale: f32,
    detail_scale: f32,
    has_cliff: u32,
    has_accent: u32,
    _pad0: u32,
    _pad1: u32,
}

#ifdef BINDLESS
struct HmsTerrainIndices {
    material: u32,
    cliff_texture: u32,
    cliff_sampler: u32,
    accent_texture: u32,
    accent_sampler: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
    local_lights: u32,
    gobo_atlas_texture: u32,
    falloff_ramp_texture: u32,
    room_lighting: u32,
    cloud: u32,
    cloud_sampler: u32,
    cloud_mask: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(114)
var<storage> hms_indices: array<HmsTerrainIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(115)
var<storage> hms_materials: array<HmsTerrainUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> hms_ext: HmsTerrainUniform;

@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var cliff_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var cliff_sampler: sampler;

@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var accent_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var accent_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
var ramp_sampler: sampler;
#ifndef PREPASS_PIPELINE
@group(#{MATERIAL_BIND_GROUP}) @binding(107)
var swtor_local_lights: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(108)
var swtor_gobo_atlas_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(109)
var swtor_falloff_ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(110)
var room_lighting: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(111)
var cloud_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(112)
var cloud_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(113)
var cloud_mask_texture: texture_2d<f32>;
#endif
#endif

fn macro_blend(xz: vec2<f32>, macro_scale: f32) -> f32 {
    let p = xz * macro_scale;
    let a = sin(p.x * 1.13 + sin(p.y * 0.71) * 1.6);
    let b = cos(p.y * 0.97 - cos(p.x * 0.63) * 1.4);
    return smoothstep(-0.35, 0.55, 0.5 * (a + b)) * 0.55;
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
    var pbr_input = pbr_input_from_material_slot(vertex_output, is_front, slot);
#ifdef MAY_DISCARD
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);
#endif

#ifdef PREPASS_PIPELINE
    return deferred_output(vertex_output, pbr_input);
#else
#ifdef BINDLESS
    let hms_idx = hms_indices[slot];
    let hms_ext = hms_materials[hms_idx.material];
    let cliff_texture = hms_idx.cliff_texture;
    let cliff_sampler = hms_idx.cliff_sampler;
    let accent_texture = hms_idx.accent_texture;
    let accent_sampler = hms_idx.accent_sampler;
    let ramp_texture = hms_idx.ramp_texture;
    let ramp_sampler = hms_idx.ramp_sampler;
    let swtor_local_lights = hms_idx.local_lights;
    let swtor_gobo_atlas_texture = hms_idx.gobo_atlas_texture;
    let swtor_falloff_ramp_texture = hms_idx.falloff_ramp_texture;
    let room_lighting = hms_idx.room_lighting;
    let cloud_texture = hms_idx.cloud;
    let cloud_sampler = hms_idx.cloud_sampler;
    let cloud_mask_texture = hms_idx.cloud_mask;
#endif
    let world_xz = vertex_output.world_position.xz;
    let layer_uv = world_xz * hms_ext.detail_scale;
    var albedo = pbr_input.material.base_color.rgb;

    if hms_ext.has_accent != 0u {
        let accent = tex_sample(accent_texture, accent_sampler, layer_uv).rgb;
        let w = macro_blend(world_xz, hms_ext.macro_scale);
        albedo = mix(albedo, accent, w);
    }

    if hms_ext.has_cliff != 0u {
        let cliff = tex_sample(cliff_texture, cliff_sampler, layer_uv).rgb;
        let up = clamp(normalize(vertex_output.world_normal).y, 0.0, 1.0);
        let slope = 1.0 - smoothstep(hms_ext.slope_min, hms_ext.slope_max, up);
        albedo = mix(albedo, cliff, slope);
    }

    pbr_input.material.base_color = vec4<f32>(albedo, pbr_input.material.base_color.a);

    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        // An unlit solid surface does not bloom.
        out.color = vec4<f32>(
            pbr_input.material.base_color.rgb,
            swtor_world_alpha(pbr_input.material.flags, pbr_input.material.base_color.a, 0.0),
        );
    } else {
        let diffuse_srgb = swtor_linear_to_srgb(pbr_input.material.base_color.rgb);
        // These layers have no gloss map, and the game's ground without one has
        // no shine.
        let gloss = vec4<f32>(0.0);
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
        let fog = swtor_prepare_fog(pbr_input.world_position.xyz, ramp_texture);
        var lamps = vec3<f32>(0.0);
        if !fog.fully_fogged {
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
                            swtor_local_lights, li, pbr_input.world_position.xyz, SWTOR_SURFACE_HEIGHTMAP,
                        ) {
                            continue;
                        }
                        lamps = lamps + swtor_eval_uber_local_light_one(
                            pbr_input, N_lit, geom_N, V_lit, diffuse_srgb, gloss, view_z,
                            63.0, true, SWTOR_SURFACE_HEIGHTMAP, 1.0,
                            swtor_listed_light(swtor_local_lights, li), swtor_gobo_atlas_texture,
                            swtor_falloff_ramp_texture, ramp_sampler,
                        );
                    }
                    break;
                }
            }
        }
        swtor_set_bloom_numbers(room_lighting);
        out.color = apply_swtor_terrain_lighting(
            pbr_input,
            ramp_texture,
            ramp_sampler,
            lamps,
            fog,
            N_lit,
            V_lit,
            diffuse_srgb,
            gloss,
            1.0,
            view_z,
        );
    }
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
