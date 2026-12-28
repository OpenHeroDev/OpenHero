// SWTOR `Skydome#firstPass` shader for OpenHero.
//
// Outputs the skydome texture unlit and applies SWTOR's skybox bloom boost
// (`saturate(dot(rgb, 0.33333) - bloomSkyboxParams.x) * bloomSkyboxParams.y`)
// so bright stars and suns glow into Bevy's HDR bloom pass.

#ifdef PREPASS_PIPELINE
#import bevy_pbr::{
    prepass_io::{VertexOutput, FragmentOutput},
    pbr_deferred_functions::deferred_output,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
}
#else
#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions::alpha_discard,
    pbr_types::STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT,
}
#ifdef BINDLESS
#import bevy_pbr::{
    mesh_bindings::mesh,
    pbr_fragment::pbr_input_from_standard_material,
}
#else
#import bevy_pbr::pbr_bindings::{material, base_color_texture, base_color_sampler}
#endif
#import viewer::swtor_lighting::{swtor_linear_to_srgb, swtor_srgb_to_linear}
#endif

struct SkydomeMaterialUniform {
    bloom_threshold: f32,
    bloom_scale: f32,
    _pad0: f32,
    _pad1: f32,
    // An environment region's sky fog colour, and the share it covers.
    fog_tint: vec4<f32>,
}

#ifdef BINDLESS
struct SkydomeIndices {
    material: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var<storage> skydome_indices: array<SkydomeIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var<storage> skydome_materials: array<SkydomeMaterialUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> sky_ext: SkydomeMaterialUniform;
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
#ifdef BINDLESS
    let slot = mesh[vertex_output.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let sky_ext = skydome_materials[skydome_indices[slot].material];
    let pbr_input = pbr_input_from_standard_material(vertex_output, is_front);
    var base_color = pbr_input.material.base_color;
    let emissive_rgb = pbr_input.material.emissive.rgb;
#else
    // The same base colour Bevy's `pbr_input_from_standard_material` builds:
    // vertex colour, times the material colour, times the texture sampled
    // through the material's `uv_transform` (the `.mat` UV scale).
    var base_color = material.base_color;
#ifdef VERTEX_COLORS
    base_color = base_color * vertex_output.color;
#endif
#ifdef VERTEX_UVS
    if (material.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
        let uv = (material.uv_transform * vec3<f32>(vertex_output.uv, 1.0)).xy;
        base_color = base_color * textureSample(base_color_texture, base_color_sampler, uv);
    }
#endif
#ifdef MAY_DISCARD
    base_color = alpha_discard(material, base_color);
#endif
    let emissive_rgb = material.emissive.rgb;
#endif
    var out: FragmentOutput;
    let rgb_srgb = swtor_linear_to_srgb(base_color.rgb);
    let luma = dot(vec3<f32>(0.33333), rgb_srgb);
    let bloom_boost = clamp(luma - sky_ext.bloom_threshold, 0.0, 1.0) * sky_ext.bloom_scale;
    var linear_col =
        swtor_srgb_to_linear(rgb_srgb) * (1.0 + bloom_boost * 1.5) + emissive_rgb;
    if sky_ext.fog_tint.a > 0.0 {
        let fogged = mix(swtor_linear_to_srgb(linear_col), sky_ext.fog_tint.rgb, sky_ext.fog_tint.a);
        linear_col = swtor_srgb_to_linear(fogged);
    }
    out.color = vec4<f32>(linear_col, base_color.a);
    return out;
#endif
}
