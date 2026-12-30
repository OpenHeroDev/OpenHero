// Dedicated batched blaster bolt shader for OpenHero.
//
// Evaluates a three-stop piecewise-linear GPU hue ramp from luminance using
// (0.33, 0.34, 0.33) channel weights, applies alpha-test cutoff (0.0079),
// and multiplies by the bloom intensity parameter.

#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
    pbr_functions::main_pass_post_lighting_processing,
    pbr_types::{PbrInput, STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT},
}
#ifdef BINDLESS
#import bevy_pbr::{
    mesh_bindings::mesh,
    pbr_bindings::{material_indices, material_array},
}
#import bevy_render::bindless::{
    bindless_samplers_filtering,
    bindless_textures_2d,
}
#else
#import bevy_pbr::pbr_bindings::{material, base_color_texture, base_color_sampler}
#endif

struct BlasterBoltUniform {
    // RGB color in .xyz, luminance stop position in .w.
    hue0: vec4<f32>,
    hue1: vec4<f32>,
    hue2: vec4<f32>,
    bloom_gain: f32,
    alpha_cutoff: f32,
    use_procedural: u32,
    _pad: u32,
}

#ifdef BINDLESS
struct BlasterBoltIndices {
    material: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var<storage> bolt_indices: array<BlasterBoltIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var<storage> bolt_materials: array<BlasterBoltUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> bolt_ext: BlasterBoltUniform;
#endif

fn eval_hue_ramp(lum: f32, bolt_ext: BlasterBoltUniform) -> vec3<f32> {
    let span0 = max(bolt_ext.hue1.w - bolt_ext.hue0.w, 0.0001);
    let span1 = max(bolt_ext.hue2.w - bolt_ext.hue1.w, 0.0001);
    let t0 = clamp((lum - bolt_ext.hue0.w) / span0, 0.0, 1.0);
    let t1 = clamp((lum - bolt_ext.hue1.w) / span1, 0.0, 1.0);
    let low = mix(bolt_ext.hue0.rgb, bolt_ext.hue1.rgb, t0);
    return mix(low, bolt_ext.hue2.rgb, t1);
}

@fragment
fn fragment(
    vertex_output: VertexOutput,
) -> FragmentOutput {
    var out: FragmentOutput;
#ifdef BINDLESS
    let slot = mesh[vertex_output.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let mat_idx = material_indices[slot];
    let material = material_array[mat_idx.material];
    let bolt_ext = bolt_materials[bolt_indices[slot].material];
#endif

    var base = material.base_color;
#ifdef VERTEX_COLORS
    base = base * vertex_output.color;
#endif
#ifdef VERTEX_UVS_A
    if bolt_ext.use_procedural == 0u && (material.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
        let uv = (material.uv_transform * vec3<f32>(vertex_output.uv, 1.0)).xy;
#ifdef BINDLESS
        base = base * textureSample(bindless_textures_2d[mat_idx.base_color_texture], bindless_samplers_filtering[mat_idx.base_color_sampler], uv);
#else
        base = base * textureSample(base_color_texture, base_color_sampler, uv);
#endif
    }
#endif
    if bolt_ext.use_procedural != 0u {
        // Procedural plasma bolt profile: hot tapered core along V with soft radial halo across U.
        let u = abs(vertex_output.uv.x * 2.0 - 1.0);
        let v = abs(vertex_output.uv.y * 2.0 - 1.0);
        var tip = 1.0 - smoothstep(0.65, 1.0, v);
        var off = u;
#ifdef VERTEX_UVS_B
        // A round bolt says how many times longer than wide it looks. Seen
        // from its front it goes over to a round spot.
        let shape = vertex_output.uv_b.x;
        if shape > 0.0 {
            let end_on = 1.0 - smoothstep(2.0, 6.0, shape);
            let past = max(v * shape - max(shape - 1.0, 0.0), 0.0);
            off = mix(u, length(vec2<f32>(u, past)), end_on);
            tip = mix(tip, 1.0, end_on);
        }
#endif
        let core = pow(clamp(1.0 - off, 0.0, 1.0), 1.6) * tip;
        let halo = pow(clamp(1.0 - off, 0.0, 1.0), 3.4) * tip;
        let intensity = clamp(core * 0.65 + halo * 0.65, 0.0, 1.0);
        base = vec4<f32>(intensity, intensity, intensity, intensity * base.a);
    }

    if bolt_ext.use_procedural == 0u {
        base = vec4<f32>(base.rgb * base.a, base.a);
    }

    if base.a < bolt_ext.alpha_cutoff {
        discard;
    }

    let lum = base.r * 0.33 + base.g * 0.34 + base.b * 0.33;
    let ramped = eval_hue_ramp(lum, bolt_ext) * bolt_ext.bloom_gain;
    let pre_fog = vec4<f32>(ramped * base.a, base.a);
    var pbr_input: PbrInput;
    pbr_input.material = material;
    pbr_input.world_position = vertex_output.world_position;
    pbr_input.frag_coord = vertex_output.position;
    pbr_input.is_orthographic = view.clip_from_view[3].w == 1.0;
    let post_fog = main_pass_post_lighting_processing(pbr_input, pre_fog);
    // Additive blaster bolts attenuate fog by 0.75 under (One, One) blend.
    out.color = mix(pre_fog, post_fog, 0.75);
    return out;
}
