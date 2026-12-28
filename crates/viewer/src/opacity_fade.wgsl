// SWTOR `OpacityFade` shader for OpenHero: the diffuse, unlit, with an
// opacity that follows the distance from the camera to the fragment,
// `mix(minOpacity, maxOpacity, saturate((d - minDistance) / (maxDistance - minDistance)))`.

#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
    pbr_types::STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT,
}
#ifdef BINDLESS
#import bevy_pbr::{
    mesh_bindings::mesh,
    pbr_bindings::{material_indices, material_array},
}
#import viewer::swtor_tex::tex_sample
#else
#import bevy_pbr::pbr_bindings::{material, base_color_texture, base_color_sampler}
#endif

struct OpacityFadeUniform {
    // min distance, max distance, opacity at the min, opacity at the max
    fade: vec4<f32>,
}

#ifdef BINDLESS
struct OpacityFadeIndices {
    material: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var<storage> fade_indices: array<OpacityFadeIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var<storage> fade_materials: array<OpacityFadeUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> fade_material: OpacityFadeUniform;
#endif

@fragment
fn fragment(
    vertex_output: VertexOutput,
) -> FragmentOutput {
#ifdef BINDLESS
    let slot = mesh[vertex_output.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let pbr_bound = material_indices[slot];
    let material = material_array[pbr_bound.material];
    let fade_ext = fade_materials[fade_indices[slot].material];
#else
    let fade_ext = fade_material;
#endif
    var base_color = material.base_color;
#ifdef VERTEX_COLORS
    base_color = base_color * vertex_output.color;
#endif
#ifdef VERTEX_UVS_A
    if (material.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
        let uv = (material.uv_transform * vec3<f32>(vertex_output.uv, 1.0)).xy;
#ifdef BINDLESS
        base_color = base_color * tex_sample(pbr_bound.base_color_texture, pbr_bound.base_color_sampler, uv);
#else
        base_color = base_color * textureSample(base_color_texture, base_color_sampler, uv);
#endif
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
