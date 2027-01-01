// SWTOR terrain painting: a tile's up to 16 layers, each one of its area's
// terrain materials, blended by the weights the tile stores per point.

#import viewer::swtor_tex::{tex_array_grad, tex_array_level, tex_level}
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
    pbr_functions::main_pass_post_lighting_processing,
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
}
#import viewer::swtor_lighting::{
    swtor_linear_to_srgb,
    swtor_prepare_fog,
    swtor_set_bloom_numbers,
    swtor_set_sun_mask,
    swtor_srgb_to_linear,
    swtor_world_sun_mask,
}
#import viewer::swtor_terrain_lighting::apply_swtor_terrain_lighting
#import viewer::swtor_char_lighting::{
    swtor_cell_count,
    swtor_cell_light,
    swtor_light_cell,
    swtor_listed_light,
    swtor_listed_light_reaches,
    swtor_set_local_specular_aa,
    swtor_set_surface_room,
    SWTOR_SURFACE_HEIGHTMAP,
    swtor_eval_uber_local_light_one,
}
#import bevy_pbr::mesh_view_bindings as view_bindings
#endif

// Each `layer` number packs what one weight slot draws, as `pack_slot` in
// `terrain_splat.rs` writes it, or is -1 for an unused slot.
struct TerrainSplatUniform {
    layer: array<vec4<i32>, 4>,
    scale: array<vec4<f32>, 4>,
    weights_size: vec4<f32>,
    colour_size: vec4<f32>,
}

/// The slot's material derives from `TerrainAntiTile`.
const TERRAIN_SLOT_ANTI_TILE: i32 = 0x100000;
/// The slot always draws its textures with their axes swapped.
const TERRAIN_SLOT_SWAPPED: i32 = 0x200000;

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
    colour_texture: u32,
    unused_112: u32,
    unused_113: u32,
    unused_114: u32,
    unused_115: u32,
    unused_116: u32,
    unused_117: u32,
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
var<private> colour_texture: u32;
var<private> room_lighting: u32;
var<private> cloud_texture: u32;
var<private> cloud_sampler: u32;
var<private> cloud_mask_texture: u32;
var<private> swtor_local_lights: u32;
var<private> swtor_gobo_atlas_texture: u32;
var<private> swtor_falloff_ramp_texture: u32;

/// Picks the material of the mesh being drawn.
fn bind_material(slot: u32) {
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
    colour_texture = bound.colour_texture;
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
#ifndef PREPASS_PIPELINE
@group(#{MATERIAL_BIND_GROUP}) @binding(111)
var colour_texture: texture_2d<f32>;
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
    var pbr_input = pbr_input_from_material_slot(vertex_output, is_front, slot);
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
    // Gloss and normal maps fade out between 85 m and 100 m, and are not read
    // beyond that.
    let detail_fade = 1.0 - smoothstep(85.0, 100.0, cam_dist);
    // How far the anti-tiling materials have changed to their distant colour.
    // The game counts in units of 10 m, so this runs from 15 m to 55 m.
    let distant_fade = clamp((cam_dist * 0.1 - 1.5) * 0.25, 0.0, 1.0);

    // Ground the fog hides completely ends as the fog's colour whatever it is
    // painted with, so neither its layers nor its lamps are worked out.
    let unlit = (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u;
    let fog = swtor_prepare_fog(vertex_output.world_position.xyz, ramp_texture);
    let fully_fogged = !unlit && fog.fully_fogged;

    // The game lights every layer on its own and adds the results. Here the
    // layers are mixed in display space first, and the ground is lit once.
    var albedo_srgb = vec3<f32>(0.0);
    var total = 0.0;
    var uber_total = 0.0;
    var gloss_accum = vec4<f32>(0.0);
    var normal_xy_accum = vec2<f32>(0.0);
    var detail_total = 0.0;

    for (var g = 0; g < 4; g = g + 1) {
        if fully_fogged || g * 4 >= slots {
            break;
        }
        // The weights have one mip level. Naming it keeps this valid after the
        // fog check, which differs between neighbouring pixels.
        let w = tex_array_level(weight_texture, weight_sampler, wuv, g, 0.0);
        let ids = splat.layer[g];
        let sc = splat.scale[g];
        for (var c = 0; c < 4; c = c + 1) {
            let slot = ids[c];
            let weight = w[c];
            if slot < 0 || weight <= 0.001 {
                continue;
            }
            let layer = slot & 0x3ff;
            let distant_layer = ((slot >> 10u) & 0x3ff) - 1;
            let swapped = (slot & TERRAIN_SLOT_SWAPPED) != 0;
            let uv = world_xz * sc[c];
            let dx = dpdx_xz * sc[c];
            let dy = dpdy_xz * sc[c];
            var uv_layer = uv;
            var dx_layer = dx;
            var dy_layer = dy;
            if swapped {
                uv_layer = uv.yx * 0.67;
                dx_layer = dx.yx * 0.67;
                dy_layer = dy.yx * 0.67;
            }

            // The diffuse textures hold display colours, which are not decoded.
            let to_distant = select(0.0, distant_fade, distant_layer >= 0);
            var colour = vec3<f32>(0.0);
            if to_distant < 1.0 {
                colour = tex_array_grad(layer_texture, layer_sampler, uv_layer, layer, dx_layer, dy_layer).rgb;
            }
            if to_distant > 0.0 {
                let distant_colour = tex_array_grad(
                    layer_texture, layer_sampler, uv * 0.075358, distant_layer,
                    dx * 0.075358, dy * 0.075358,
                ).rgb;
                colour = mix(colour, distant_colour, to_distant);
            }
            albedo_srgb = albedo_srgb + colour * weight;
            total = total + weight;
            if (slot & TERRAIN_SLOT_ANTI_TILE) == 0 {
                uber_total = uber_total + weight;
            }

            if detail_fade > 0.0 && weight > 0.05 {
                detail_total = detail_total + weight;
                if has_gloss {
                    let gs = tex_array_grad(gloss_texture, gloss_sampler, uv_layer, layer, dx_layer, dy_layer);
                    gloss_accum = gloss_accum + gs * weight;
                }
                if has_normal {
                    let ns = tex_array_grad(normal_texture, normal_sampler, uv_layer, layer, dx_layer, dy_layer);
                    // Along the mesh's tangent and bitangent, whose second
                    // axis runs against the game's.
                    let nxy = select(
                        vec2<f32>(ns.r * 2.0 - 1.0, ns.g * 2.0 - 1.0),
                        vec2<f32>(ns.a * 2.0 - 1.0, -(ns.g * 2.0 - 1.0)),
                        normal_dxt5nm,
                    );
                    // With the axes swapped the game takes x from the negated
                    // y and y from the negated x. Since the second axis is
                    // already negated here, that is a plain swap.
                    normal_xy_accum = normal_xy_accum + select(nxy, nxy.yx, swapped) * weight;
                }
            }
        }
    }
    var uber_share = 1.0;
    if total > 0.001 {
        albedo_srgb = albedo_srgb / total;
        uber_share = uber_total / total;
    } else {
        albedo_srgb = swtor_linear_to_srgb(pbr_input.material.base_color.rgb);
    }
    if !fully_fogged {
        // The tile's painted colour, one texel for each grid point. It is
        // clamped and has no mips, as the weights, and shares their sampler.
        let colour_size = splat.colour_size.xy;
        let cuv = (vertex_output.uv * (colour_size - vec2<f32>(1.0)) + vec2<f32>(0.5)) / colour_size;
        albedo_srgb = albedo_srgb * tex_level(colour_texture, weight_sampler, cuv, 0.0).rgb;
    }

    // The specular colour in RGB and the exponent in alpha. Ground without a
    // gloss map has no shine.
    var gloss = vec4<f32>(0.0);
    if has_gloss && detail_total > 0.0 {
        gloss = gloss_accum / detail_total;
        gloss = vec4<f32>(gloss.rgb * detail_fade, gloss.a);
    }
#ifdef VERTEX_TANGENTS
    if has_normal && detail_total > 0.0 {
        let nxy = (normal_xy_accum / detail_total) * detail_fade;
        let nz = sqrt(max(1.0 - dot(nxy, nxy), 0.0));
        let vn = normalize(pbr_input.world_normal);
        let t = normalize(vertex_output.world_tangent.xyz);
        let b = vertex_output.world_tangent.w * cross(vn, t);
        pbr_input.N = normalize(t * nxy.x + b * nxy.y + vn * nz);
    }
#endif

    var out: FragmentOutput;
    if unlit {
        // An unlit solid surface does not bloom.
        out.color = vec4<f32>(swtor_srgb_to_linear(albedo_srgb), 0.0);
    } else {
        pbr_input.material.base_color.a = 1.0;
        let view_z = dot(vec4<f32>(
            view_bindings::view.view_from_world[0].z,
            view_bindings::view.view_from_world[1].z,
            view_bindings::view.view_from_world[2].z,
            view_bindings::view.view_from_world[3].z,
        ), pbr_input.world_position);
        let N = normalize(pbr_input.N);
        let V = normalize(pbr_input.V);
        swtor_set_local_specular_aa(N);
        // The placed lamps, each through its own ramp, falloff and projected
        // map, as the characters take them.
        var lamps = vec3<f32>(0.0);
        if !fully_fogged {
            let WN = normalize(pbr_input.world_normal);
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
                            pbr_input, N, WN, V, albedo_srgb, gloss, view_z,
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
            N,
            V,
            albedo_srgb,
            gloss,
            uber_share,
            view_z,
        );
    }
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
