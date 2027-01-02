// SWTOR `Uber` world material shader for OpenHero.
//
// Replaces Bevy's GGX PBR with SWTOR's exact decompiled `Uber` lighting model:
// 2D ramp lighting, Phong specular (`gloss.a * 63 + 1`), stylized rim light,
// hemisphere sky reflection, per-pixel contrast curve (`1.08 - 0.13 * NdotL * shadow`),
// and additive local lights.
//
// The same shader draws `UberEnvBlend`: an area's environment blend (moss,
// sand, snow, grime) laid over the material by how much the surface faces
// up, before the lighting runs. `UBER_SCROLLING` is `UberScrolling`, two
// surfaces that move over each other, and `UBER_ROCK` is `Rock`, a surface
// with a detail normal map and a colour projected along the world's axes.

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
#import bevy_pbr::pbr_bindings::{
    material,
    base_color_texture,
    base_color_sampler,
    normal_map_texture,
    normal_map_sampler,
}
#endif
#import bevy_pbr::mesh_functions
#import viewer::swtor_lighting::{
    apply_swtor_uber_lighting_with_lamps_and_fog,
    swtor_extract_gloss_srgb,
    swtor_linear_to_srgb,
    swtor_prepare_fog,
    swtor_set_bloom_numbers,
    swtor_set_occlusion,
    swtor_set_reflection,
    swtor_set_sun_mask,
    swtor_srgb_to_linear,
    swtor_world_alpha,
    swtor_world_reflection,
    swtor_world_sun_mask,
}
#import bevy_pbr::utils::one_at_a_time
#import viewer::swtor_char_lighting::{
    SWTOR_SURFACE_GRANNY,
    swtor_eval_uber_local_light_one,
    swtor_cell_count,
    swtor_cell_light,
    swtor_light_cell,
    swtor_listed_light,
    swtor_listed_light_reaches,
    swtor_preview_view,
    swtor_sample_ssao,
    swtor_set_surface_room,
    swtor_set_local_specular_aa,
    swtor_uber_ao,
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
    // The environment reflection's intensity, blur, contrast and gloss tint.
    reflection: vec4<f32>,
    // x: a raw gloss map is bound; y: what the detail map is read for
    // (1: its red channel holds crevices, 2: its alpha weighs the
    // reflection); z: the cut-off of an `UberScrolling` surface's opacity.
    surface: vec4<f32>,
    // The numbers of `UberScrolling` and `Rock`; `SurfaceLayers` lists them.
    layers: array<vec4<f32>, 4>,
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
    room_lighting: u32,
    cloud: u32,
    cloud_sampler: u32,
    cloud_mask: u32,
    gloss_map: u32,
    gloss_sampler: u32,
    detail_map: u32,
    layer_diffuse: u32,
    layer_normal: u32,
    layer_gloss: u32,
    layer_mask: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(121)
var<storage> uber_indices: array<UberMaterialIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(122)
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
@group(#{MATERIAL_BIND_GROUP}) @binding(110)
var room_lighting: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(111)
var cloud_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(112)
var cloud_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(113)
var cloud_mask_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(114)
var gloss_map: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(115)
var gloss_sampler: sampler;
@group(#{MATERIAL_BIND_GROUP}) @binding(116)
var detail_map: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(117)
var layer_diffuse: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(118)
var layer_normal: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(119)
var layer_gloss: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(120)
var layer_mask: texture_2d<f32>;
#endif
#endif

#ifndef PREPASS_PIPELINE
#ifdef UBER_SCROLLING
/// Texture coordinates turned about `motion.zw` at `turn` radians a second
/// and moved by `motion.xy` a second.
fn moved_uv(uv: vec2<f32>, motion: vec4<f32>, turn: f32, time: f32) -> vec2<f32> {
    let angle = fract(time * turn / 6.2831853 + 0.5) * 6.2831853 - 3.1415927;
    let c = cos(angle);
    let s = sin(angle);
    let from_pivot = uv - motion.zw;
    let turned = vec2<f32>(
        from_pivot.x * c - from_pivot.y * s,
        from_pivot.x * s + from_pivot.y * c,
    );
    return turned + motion.zw + fract(time * motion.xy);
}
#endif

/// The tangent-space normal of a packed rotation map (x in alpha, y in
/// green), with y turned to Bevy's bitangent.
fn unpack_rotation(packed: vec4<f32>) -> vec3<f32> {
    let xy = vec2<f32>(packed.a * 2.0 - 1.0, 1.0 - packed.g * 2.0);
    return vec3<f32>(xy, sqrt(max(1.0 - dot(xy, xy), 0.0)));
}

/// The same from a normal map that was unpacked when it was loaded.
fn unpack_normal_map(texel: vec4<f32>) -> vec3<f32> {
    let xy = texel.xy * 2.0 - 1.0;
    return vec3<f32>(xy, sqrt(max(1.0 - dot(xy, xy), 0.0)));
}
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
    let room_lighting = bound.room_lighting;
    let cloud_texture = bound.cloud;
    let cloud_sampler = bound.cloud_sampler;
    let cloud_mask_texture = bound.cloud_mask;
    let gloss_map = bound.gloss_map;
    let gloss_sampler = bound.gloss_sampler;
    let detail_map = bound.detail_map;
    let layer_diffuse = bound.layer_diffuse;
    let layer_normal = bound.layer_normal;
    let layer_gloss = bound.layer_gloss;
    let layer_mask = bound.layer_mask;
    let normal_map_texture = pbr_bound.normal_map_texture;
    let normal_map_sampler = pbr_bound.normal_map_sampler;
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
        // An unlit solid surface does not bloom.
        base_color.a = swtor_world_alpha(material.flags, base_color.a, 0.0);
        out.color = main_pass_post_lighting_processing(pbr_input, base_color);
        return out;
    }

    var pbr_input = pbr_input_from_standard_material(vertex_output, is_front);
#ifdef MAY_DISCARD
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);
#endif
    var diffuse_srgb = swtor_linear_to_srgb(pbr_input.material.base_color.rgb);
    // The game's gloss map: the specular colour, and the exponent in alpha.
    var gloss = swtor_extract_gloss_srgb(pbr_input, diffuse_srgb);
    // What the environment reflection is weighed by: the diffuse's alpha.
    var refl_mask = pbr_input.material.base_color.a;
#ifdef VERTEX_UVS_A
    let surface_uv = (material.uv_transform * vec3<f32>(vertex_output.uv, 1.0)).xy;
    if uber_ext.surface.x > 0.5 {
        gloss = tex_sample(gloss_map, gloss_sampler, surface_uv);
    }
#ifdef SWTOR_WORLD_ENVMAP
    if uber_ext.surface.y > 1.5 {
        refl_mask = tex_sample(detail_map, gloss_sampler, surface_uv).a;
    }
#endif
#ifdef UBER_SCROLLING
    {
        let time = view_bindings::globals.time;
        let turns = uber_ext.layers[3];
#ifdef VERTEX_UVS_B
        let second_uv = vertex_output.uv_b;
#else
        let second_uv = vertex_output.uv;
#endif
        let uv0 = moved_uv(vertex_output.uv, uber_ext.layers[0], turns.x, time);
        let uv1 = moved_uv(second_uv, uber_ext.layers[1], turns.y, time);
        // No loaded model carries a third set here, so the mask that moves
        // on it takes the second.
        let uv2 = moved_uv(second_uv, uber_ext.layers[2], turns.z, time);
        let d1 = tex_sample(base_color_texture, base_color_sampler, uv0);
        let d2 = tex_sample(layer_diffuse, gloss_sampler, uv1);
        let mask = tex_sample(layer_mask, gloss_sampler, uv2).a;
        let blend = d2.a * mask;
        let alpha = (d1.a + d2.a) * mask * 0.5;
        if alpha < uber_ext.surface.z {
            discard;
        }
        diffuse_srgb = mix(swtor_linear_to_srgb(d1.rgb), swtor_linear_to_srgb(d2.rgb), blend);
        gloss = mix(
            tex_sample(gloss_map, gloss_sampler, uv0),
            tex_sample(layer_gloss, gloss_sampler, uv1),
            blend,
        );
        refl_mask = alpha;
        pbr_input.material.base_color.a = select(alpha, 1.0, uber_ext.surface.z > 0.0);
#ifdef VERTEX_TANGENTS
        let n = mix(
            unpack_normal_map(tex_sample(normal_map_texture, normal_map_sampler, uv0)),
            unpack_rotation(tex_sample(layer_normal, gloss_sampler, uv1)),
            blend,
        );
        let vn = normalize(pbr_input.world_normal);
        let t = normalize(vertex_output.world_tangent.xyz);
        let b = vertex_output.world_tangent.w * cross(vn, t);
        pbr_input.N = normalize(t * n.x + b * n.y + vn * n.z);
#endif
    }
#endif
#ifdef UBER_ROCK
    {
        let vn = normalize(pbr_input.world_normal);
        // The game measures the world in units of ten metres.
        let world = pbr_input.world_position.xyz;
        let colour = uber_ext.layers[0];
        let sizes = uber_ext.layers[1];
#ifdef VERTEX_TANGENTS
        // The detail normal is laid over the surface's own and fades out
        // between 20 and 90 metres.
        let away = distance(world, view_bindings::view.world_position) * 0.1;
        let fade = clamp((away - 2.0) / 7.0, 0.0, 1.0);
        if fade < 1.0 {
            let n1 = unpack_normal_map(tex_sample(normal_map_texture, normal_map_sampler, surface_uv));
            let n2 = unpack_rotation(tex_sample(layer_normal, gloss_sampler, vertex_output.uv * sizes.yz));
            let a = n1 + vec3<f32>(0.0, 0.0, 1.0);
            let c = n2 * vec3<f32>(-1.0, -1.0, 1.0);
            let laid = a * dot(a, c) / a.z - c;
            let n = mix(laid, n1, fade);
            let t = normalize(vertex_output.world_tangent.xyz);
            let b = vertex_output.world_tangent.w * cross(vn, t);
            pbr_input.N = normalize(t * n.x + b * n.y + vn * n.z);
        }
#endif
        if colour.w > 0.0 {
            let q = world / max(abs(sizes.x), 1e-3);
            var weight = vn * vn;
            weight = weight / max(weight.x + weight.y + weight.z, 1e-5);
            let along_x = swtor_linear_to_srgb(tex_sample(layer_diffuse, gloss_sampler, q.zy).rgb);
            let along_y = swtor_linear_to_srgb(tex_sample(layer_diffuse, gloss_sampler, q.zx).rgb);
            let along_z = swtor_linear_to_srgb(tex_sample(layer_diffuse, gloss_sampler, q.xy).rgb);
            let projected = mix(mix(along_x, along_z, weight.z), along_y, weight.y);
            let luma = dot(diffuse_srgb, vec3<f32>(0.299, 0.587, 0.114));
            let tinted = mix(colour.rgb, projected, 0.4) * mix(diffuse_srgb, vec3<f32>(luma), 0.5);
            diffuse_srgb = diffuse_srgb + colour.w * (2.0 * tinted - diffuse_srgb);
        }
    }
#endif
#endif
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
        // layer's alpha. A blend that asks for it gathers in the crevices
        // the material's rotation map marks in red.
        var cover = clamp(p1.z * (mapped.y - vn.y) + vn.y + p1.w, 0.0, 1.0);
        cover = clamp((cover - 0.5) * p2.x + env_d.a, 0.0, 1.0);
        if uber_ext.env_extra.y > 0.5 && uber_ext.surface.y > 0.5 && uber_ext.surface.y < 1.5 {
            let red = tex_sample(detail_map, gloss_sampler, surface_uv).r;
            cover = clamp(clamp((red - 0.5) * p2.w + 0.5, 0.0, 1.0) + cover, 0.0, 1.0);
        }
        // The colour blends by `cover * p1.y`, in the game's sRGB terms.
        let colour_mix = clamp(cover * p1.y, 0.0, 1.0);
        let env_srgb = swtor_linear_to_srgb(env_d.rgb);
        diffuse_srgb = mix(diffuse_srgb, env_srgb, colour_mix);
        refl_mask = mix(refl_mask, env_d.a, colour_mix);
        // The specular colour moves toward the grey in the blend normal's
        // red channel, and the exponent toward the blend's own (`p1.x`).
        gloss = mix(gloss, vec4<f32>(vec3<f32>(env_n.r), p1.x), cover);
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
        out.color = vec4<f32>(
            swtor_srgb_to_linear(diffuse_srgb),
            swtor_world_alpha(pbr_input.material.flags, pbr_input.material.base_color.a, 0.0),
        );
    } else {
        // The placed lamps, each through its own ramp, falloff and projected
        // map, as the characters take them.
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
#ifdef SWTOR_WORLD_ENVMAP
            let reflected = swtor_world_reflection(
                N, V, reflect(-V, N), gloss, refl_mask, uber_ext.reflection,
            );
            swtor_set_reflection(reflected.rgb);
            diffuse_srgb = diffuse_srgb * reflected.w;
#endif
            let sun_mask = swtor_world_sun_mask(
                room_lighting, pbr_input.world_position.xyz,
                cloud_texture, cloud_sampler, cloud_mask_texture,
            );
            // A held weapon is also drawn in the interface's previews.
            if sun_mask < 1.0 && !swtor_preview_view() {
                swtor_set_sun_mask(sun_mask);
            }
            // The lamps take the raw occlusion, and the sun takes the curved one.
            let ssao = swtor_sample_ssao(pbr_input.frag_coord.xy);
            swtor_set_occlusion(swtor_uber_ao(ssao));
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
                            pbr_input, N, geom_N, V, diffuse_srgb, gloss, view_z,
                            uber_ext.spec_power_scale, uber_ext.apply_contrast_gamma != 0u, SWTOR_SURFACE_GRANNY, ssao,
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
