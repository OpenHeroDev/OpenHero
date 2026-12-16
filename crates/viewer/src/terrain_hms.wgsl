// Multi-layer outdoor terrain material extension (`HMS Uber`) for OpenHero.
//
// Blends up to three area `.emt` environment layers over `.hms` heightfield
// tiles: flat ground (base_color_texture + normal_map_texture), a macro
// ground accent layer to break up repetition, and a cliff/rock layer blended
// automatically onto steep slopes.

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
#import viewer::swtor_lighting::apply_swtor_uber_lighting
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

fn macro_blend(xz: vec2<f32>) -> f32 {
    let p = xz * hms_ext.macro_scale;
    let a = sin(p.x * 1.13 + sin(p.y * 0.71) * 1.6);
    let b = cos(p.y * 0.97 - cos(p.x * 0.63) * 1.4);
    return smoothstep(-0.35, 0.55, 0.5 * (a + b)) * 0.55;
}

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(vertex_output, is_front);
#ifdef MAY_DISCARD
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);
#endif

#ifdef PREPASS_PIPELINE
    return deferred_output(vertex_output, pbr_input);
#else
    let world_xz = vertex_output.world_position.xz;
    let layer_uv = world_xz * hms_ext.detail_scale;
    var albedo = pbr_input.material.base_color.rgb;

    if hms_ext.has_accent != 0u {
        let accent = textureSample(accent_texture, accent_sampler, layer_uv).rgb;
        let w = macro_blend(world_xz);
        albedo = mix(albedo, accent, w);
    }

    if hms_ext.has_cliff != 0u {
        let cliff = textureSample(cliff_texture, cliff_sampler, layer_uv).rgb;
        let up = clamp(normalize(vertex_output.world_normal).y, 0.0, 1.0);
        let slope = 1.0 - smoothstep(hms_ext.slope_min, hms_ext.slope_max, up);
        albedo = mix(albedo, cliff, slope);
    }

    pbr_input.material.base_color = vec4<f32>(albedo, pbr_input.material.base_color.a);

    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) != 0u {
        out.color = pbr_input.material.base_color;
    } else {
        out.color = apply_swtor_uber_lighting(
            pbr_input,
            ramp_texture,
            ramp_sampler,
            63.0,
            true,
        );
    }
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
#endif
}
