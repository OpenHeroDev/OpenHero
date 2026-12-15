// SWTOR `OpacityFade` shader for OpenHero: the diffuse, unlit, with an
// opacity that follows the distance from the camera to the fragment,
// `mix(minOpacity, maxOpacity, saturate((d - minDistance) / (maxDistance - minDistance)))`.

#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
    pbr_bindings::{material, base_color_texture, base_color_sampler},
    pbr_types::STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT,
}

struct OpacityFadeUniform {
    // min distance, max distance, opacity at the min, opacity at the max
    fade: vec4<f32>,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> fade_ext: OpacityFadeUniform;

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) _is_front: bool,
) -> FragmentOutput {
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
    let d = distance(view.world_position, vertex_output.world_position.xyz);
    let span = max(fade_ext.fade.y - fade_ext.fade.x, 0.0001);
    let t = clamp((d - fade_ext.fade.x) / span, 0.0, 1.0);
    let opacity = mix(fade_ext.fade.z, fade_ext.fade.w, t);
    var out: FragmentOutput;
    out.color = vec4<f32>(base_color.rgb, opacity);
    return out;
}
