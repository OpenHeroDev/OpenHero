// SWTOR terrain painting: a tile's up to 16 layers, each one of its area's
// terrain materials, blended by the weights the tile stores per point.

#import viewer::swtor_tex::{tex_array_grad, tex_array_level, tex_load}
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
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
}
#import viewer::swtor_lighting::{
    apply_swtor_uber_lighting_with_lamps,
    swtor_extract_gloss,
    swtor_is_fully_fogged,
    swtor_linear_to_srgb,
    swtor_set_sun_mask,
    swtor_world_sun_mask,
}
#import viewer::swtor_char_lighting::{
    swtor_light_cell,
    swtor_light_cell_index,
    swtor_listed_light,
    swtor_listed_light_near,
    swtor_set_surface_room,
    SWTOR_SURFACE_HEIGHTMAP,
    swtor_eval_uber_local_light_one,
}
#import bevy_pbr::mesh_view_bindings as view_bindings
#endif

struct TerrainSplatUniform {
    layer: array<vec4<i32>, 4>,
    scale: array<vec4<f32>, 4>,
    weights_size: vec4<f32>,
}

#ifdef BINDLESS
// Every material of a batch shares these; a mesh's slot picks its own row of
// numbers, and a texture or sampler is its number in the shared arrays.
#import bevy_pbr::mesh_bindings::mesh
struct MaterialIndices {
    material: u32,
    layer_texture: u32,
    layer_sampler: u32,
    weight_texture: u32,
    weight_sampler: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
    gloss_texture: u32,
    gloss_sampler: u32,
    normal_texture: u32,
    normal_sampler: u32,
    clip_diffuse: u32,
    clip_diffuse_sampler: u32,
    clip_normal: u32,
    clip_normal_sampler: u32,
    clip_gloss: u32,
    clip_gloss_sampler: u32,
    clip_params: u32,
    unused_118: u32,
    unused_119: u32,
    room_lighting: u32,
    cloud: u32,
    cloud_sampler: u32,
    cloud_mask: u32,
    unused_124: u32,
    swtor_local_lights: u32,
    swtor_gobo_atlas_texture: u32,
    swtor_falloff_ramp_texture: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(130)
var<storage> bound_indices: array<MaterialIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(131)
var<storage> bound_materials: array<TerrainSplatUniform>;
var<private> splat: TerrainSplatUniform;
var<private> layer_texture: u32;
var<private> layer_sampler: u32;
var<private> weight_texture: u32;
var<private> weight_sampler: u32;
var<private> ramp_texture: u32;
var<private> ramp_sampler: u32;
var<private> gloss_texture: u32;
var<private> gloss_sampler: u32;
var<private> normal_texture: u32;
var<private> normal_sampler: u32;
var<private> clip_diffuse: u32;
var<private> clip_diffuse_sampler: u32;
var<private> clip_normal: u32;
var<private> clip_normal_sampler: u32;
var<private> clip_gloss: u32;
var<private> clip_gloss_sampler: u32;
var<private> clip_params: u32;
var<private> room_lighting: u32;
var<private> cloud_texture: u32;
var<private> cloud_sampler: u32;
var<private> cloud_mask_texture: u32;
var<private> swtor_local_lights: u32;
var<private> swtor_gobo_atlas_texture: u32;
var<private> swtor_falloff_ramp_texture: u32;

/// Picks the material of the mesh being drawn.
fn bind_material(instance_index: u32) {
    let slot = mesh[instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let bound = bound_indices[slot];
    splat = bound_materials[bound.material];
    layer_texture = bound.layer_texture;
    layer_sampler = bound.layer_sampler;
    weight_texture = bound.weight_texture;
    weight_sampler = bound.weight_sampler;
    ramp_texture = bound.ramp_texture;
    ramp_sampler = bound.ramp_sampler;
    gloss_texture = bound.gloss_texture;
    gloss_sampler = bound.gloss_sampler;
    normal_texture = bound.normal_texture;
    normal_sampler = bound.normal_sampler;
    clip_diffuse = bound.clip_diffuse;
    clip_diffuse_sampler = bound.clip_diffuse_sampler;
    clip_normal = bound.clip_normal;
    clip_normal_sampler = bound.clip_normal_sampler;
    clip_gloss = bound.clip_gloss;
    clip_gloss_sampler = bound.clip_gloss_sampler;
    clip_params = bound.clip_params;
    room_lighting = bound.room_lighting;
    cloud_texture = bound.cloud;
    cloud_sampler = bound.cloud_sampler;
    cloud_mask_texture = bound.cloud_mask;
    swtor_local_lights = bound.swtor_local_lights;
    swtor_gobo_atlas_texture = bound.swtor_gobo_atlas_texture;
    swtor_falloff_ramp_texture = bound.swtor_falloff_ramp_texture;
}
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> splat: TerrainSplatUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var layer_texture: texture_2d_array<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var layer_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var weight_texture: texture_2d_array<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var weight_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var ramp_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
var ramp_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(107)
var gloss_texture: texture_2d_array<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(108)
var gloss_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(109)
var normal_texture: texture_2d_array<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(110)
var normal_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(111)
var clip_diffuse: texture_2d_array<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(112)
var clip_diffuse_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(113)
var clip_normal: texture_2d_array<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(114)
var clip_normal_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(115)
var clip_gloss: texture_2d_array<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(116)
var clip_gloss_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(117)
var clip_params: texture_2d<f32>;
#ifndef PREPASS_PIPELINE
@group(#{MATERIAL_BIND_GROUP}) @binding(120)
var room_lighting: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(121)
var cloud_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(122)
var cloud_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(123)
var cloud_mask_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(125)
var swtor_local_lights: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(126)
var swtor_gobo_atlas_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(127)
var swtor_falloff_ramp_texture: texture_2d<f32>;
#endif

/// A material with a bind group of its own has nothing to pick.
fn bind_material(instance_index: u32) {}
#endif

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    bind_material(vertex_output.instance_index);
    var pbr_input = pbr_input_from_standard_material(vertex_output, is_front);
#ifdef MAY_DISCARD
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);
#endif

#ifdef PREPASS_PIPELINE
    return deferred_output(vertex_output, pbr_input);
#else
    // The mesh's UV runs 0..1 over the tile; weight point centres sit on
    // texel centres.
    let size = splat.weights_size.xy;
    let wuv = (vertex_output.uv * (size - vec2<f32>(1.0)) + vec2<f32>(0.5)) / size;
    let slots = i32(splat.weights_size.z);
    let world_xz = vertex_output.world_position.xz;
    let dpdx_xz = dpdx(world_xz);
    let dpdy_xz = dpdy(world_xz);
    let cam_dist = length(view_bindings::view.world_position - vertex_output.world_position.xyz);
    let flags = u32(splat.weights_size.w + 0.5);
    let has_gloss = (flags & 1u) != 0u;
    let has_normal = (flags & 2u) != 0u;
    let normal_dxt5nm = (flags & 4u) != 0u;
    let near_detail = cam_dist < 100.0;

    // Ground the fog hides completely ends as the fog's colour whatever it is
    // painted with, so neither its layers nor its lamps are worked out.
    let unlit = (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u;
    let fully_fogged = !unlit
        && swtor_is_fully_fogged(vertex_output.world_position.xyz, ramp_texture);

    var albedo = vec3<f32>(0.0);
    var total = 0.0;
    var gloss_accum = vec4<f32>(0.0);
    var gloss_total = 0.0;
    var normal_xy_accum = vec2<f32>(0.0);
    var normal_total = 0.0;

    // Sample pre-baked toroidal GPU ClipMap rings beyond 16 m (closer terrain
    // uses direct splatting for full native texel sharpness).
    var used_clipmap = false;
    if !fully_fogged && cam_dist >= 16.0 {
        let cp0 = tex_load(clip_params, vec2<i32>(0, 0));
        if cp0.z > 0.5 {
            let cp1 = tex_load(clip_params, vec2<i32>(1, 0));
            let dist_xz = max(abs(world_xz.x - cp0.x), abs(world_xz.y - cp0.y));
            var ring: i32 = -1;
            for (var r = 0; r < 4; r = r + 1) {
                if dist_xz < cp1[r] * 0.45 {
                    ring = r;
                    break;
                }
            }
            if ring >= 0 {
                let vr = tex_load(clip_params, vec2<i32>(2 + ring, 0));
                if world_xz.x >= vr.x && world_xz.x <= vr.z && world_xz.y >= vr.y && world_xz.y <= vr.w {
                    let ext = cp1[ring];
                    let cuv = fract(world_xz / ext);
                    let cdx = dpdx_xz / ext;
                    let cdy = dpdy_xz / ext;
                    let cd = tex_array_grad(clip_diffuse, clip_diffuse_sampler, cuv, ring, cdx, cdy);
                    if cd.a > 0.5 {
                        albedo = cd.rgb;
                        total = 1.0;
                        used_clipmap = true;
                        if near_detail {
                            if has_gloss {
                                gloss_accum = tex_array_grad(clip_gloss, clip_gloss_sampler, cuv, ring, cdx, cdy);
                                gloss_total = 1.0;
                            }
                            if has_normal {
                                let cn = tex_array_grad(clip_normal, clip_normal_sampler, cuv, ring, cdx, cdy);
                                if cn.a > 0.5 {
                                    normal_xy_accum = cn.xy * 2.0 - 1.0;
                                    normal_total = 1.0;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    for (var g = 0; g < 4; g = g + 1) {
        if used_clipmap || fully_fogged || g * 4 >= slots {
            break;
        }
        // The weights have one mip level. Naming it keeps this valid after the
        // fog check, which differs between neighbouring pixels.
        let w = tex_array_level(weight_texture, weight_sampler, wuv, g, 0.0);
        let ids = splat.layer[g];
        let sc = splat.scale[g];
        for (var c = 0; c < 4; c = c + 1) {
            let layer = ids[c];
            let weight = w[c];
            if layer < 0 || weight <= 0.001 {
                continue;
            }
            let s = sc[c];
            let uv_layer = world_xz * s;
            let dx_layer = dpdx_xz * s;
            let dy_layer = dpdy_xz * s;
            let colour = tex_array_grad(layer_texture, layer_sampler, uv_layer, layer, dx_layer, dy_layer).rgb;
            // Height-biased splat transitions via diffuse luma: bright/raised
            // features (cobblestones, rocks) break cleanly through grass/sand
            // at transition boundaries without disturbing single-layer zones.
            let luma = dot(colour, vec3<f32>(0.299, 0.587, 0.114));
            let h_weight = max(weight + (luma - 0.5) * 0.28 * weight * (1.0 - weight), 0.0001);
            albedo = albedo + colour * h_weight;
            total = total + h_weight;

            if near_detail && weight > 0.05 {
                if has_gloss {
                    let gs = tex_array_grad(gloss_texture, gloss_sampler, uv_layer, layer, dx_layer, dy_layer);
                    gloss_accum = gloss_accum + gs * h_weight;
                    gloss_total = gloss_total + h_weight;
                }
                if has_normal {
                    let ns = tex_array_grad(normal_texture, normal_sampler, uv_layer, layer, dx_layer, dy_layer);
                    let nxy = select(
                        vec2<f32>(ns.r * 2.0 - 1.0, ns.g * 2.0 - 1.0),
                        vec2<f32>(ns.a * 2.0 - 1.0, -(ns.g * 2.0 - 1.0)),
                        normal_dxt5nm,
                    );
                    normal_xy_accum = normal_xy_accum + nxy * h_weight;
                    normal_total = normal_total + h_weight;
                }
            }
        }
    }
    if total > 0.001 {
        albedo = albedo / total;
    } else {
        albedo = pbr_input.material.base_color.rgb;
    }
    // Subtle procedural world-XZ macro variation past 40 m to break up distant
    // ground tiling at zero extra texture fetches.
    let macro_fade = smoothstep(40.0, 120.0, cam_dist);
    if macro_fade > 0.001 {
        let p = world_xz * 0.037;
        let macro_wave = sin(p.x) * cos(p.y) * 0.5 + sin(p.x * 0.43 + p.y * 0.61) * 0.5;
        albedo = albedo * (1.0 + macro_wave * 0.07 * macro_fade);
    }
    pbr_input.material.base_color = vec4<f32>(albedo, 1.0);

    let detail_fade = 1.0 - smoothstep(85.0, 100.0, cam_dist);
    if gloss_total > 0.001 && detail_fade > 0.001 {
        let g_avg = gloss_accum / gloss_total;
        let g_spec = dot(g_avg.rgb, vec3<f32>(0.299, 0.587, 0.114));
        let g_exp = select(g_spec, g_avg.a, g_avg.a < 0.995);
        let target_rough = clamp(1.0 - g_exp * 0.85, 0.15, 1.0);
        pbr_input.material.perceptual_roughness = mix(
            pbr_input.material.perceptual_roughness,
            target_rough,
            detail_fade,
        );
    }
#ifdef VERTEX_TANGENTS
    if normal_total > 0.001 && detail_fade > 0.001 {
        let nxy = (normal_xy_accum / normal_total) * detail_fade;
        let nz = sqrt(max(1.0 - dot(nxy, nxy), 0.0));
        let vn = normalize(pbr_input.world_normal);
        let t = normalize(vertex_output.world_tangent.xyz);
        let b = vertex_output.world_tangent.w * cross(vn, t);
        pbr_input.N = normalize(t * nxy.x + b * nxy.y + vn * nz);
    }
#endif

    var out: FragmentOutput;
    if unlit {
        out.color = pbr_input.material.base_color;
    } else {
        // The placed lamps, each through its own ramp, falloff and projected
        // map, as the characters take them.
        var lamps = vec3<f32>(0.0);
        if !fully_fogged {
            let diffuse_srgb = swtor_linear_to_srgb(pbr_input.material.base_color.rgb);
            let gloss = swtor_extract_gloss(pbr_input);
            let view_z = dot(vec4<f32>(
                view_bindings::view.view_from_world[0].z,
                view_bindings::view.view_from_world[1].z,
                view_bindings::view.view_from_world[2].z,
                view_bindings::view.view_from_world[3].z,
            ), pbr_input.world_position);
            let N = normalize(pbr_input.N);
            let WN = normalize(pbr_input.world_normal);
            let V = normalize(pbr_input.V);
            swtor_set_sun_mask(swtor_world_sun_mask(
                room_lighting, pbr_input.world_position.xyz,
                cloud_texture, cloud_sampler, cloud_mask_texture,
            ));
            swtor_set_surface_room(ramp_texture);
            let cell = swtor_light_cell(swtor_local_lights, pbr_input.world_position.xyz);
            for (var ci: u32 = 0u; ci < cell.count; ci = ci + 1u) {
                let li = swtor_light_cell_index(swtor_local_lights, cell, ci);
                let near = swtor_listed_light_near(
                    swtor_local_lights,
                    li,
                    pbr_input.world_position.xyz,
                    SWTOR_SURFACE_HEIGHTMAP,
                );
                if !near.reaches {
                    continue;
                }
                lamps = lamps + swtor_eval_uber_local_light_one(
                    pbr_input, N, WN, V, diffuse_srgb, gloss, view_z,
                    63.0, true, SWTOR_SURFACE_HEIGHTMAP,
                    swtor_listed_light(swtor_local_lights, near), swtor_gobo_atlas_texture,
                    swtor_falloff_ramp_texture, ramp_sampler,
                );
            }
        }
        out.color = apply_swtor_uber_lighting_with_lamps(
            pbr_input,
            ramp_texture,
            ramp_sampler,
            63.0,
            true,
            lamps,
        );
    }
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
