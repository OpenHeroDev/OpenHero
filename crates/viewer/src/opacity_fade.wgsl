// SWTOR `OpacityFade` shader for OpenHero: the diffuse, unlit, with an
// opacity that follows the distance from the camera to the fragment,
// `mix(minOpacity, maxOpacity, saturate((d - minDistance) / (maxDistance - minDistance)))`.

#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
    pbr_fragment::pbr_input_from_standard_material,
}
#ifdef BINDLESS
#import bevy_pbr::mesh_bindings::mesh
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
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    let pbr_input = pbr_input_from_standard_material(vertex_output, is_front);
    let base_color = pbr_input.material.base_color;
#ifdef BINDLESS
    let slot = mesh[vertex_output.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let fade_ext = fade_materials[fade_indices[slot].material];
#else
    let fade_ext = fade_material;
#endif
    let d = distance(view.world_position, vertex_output.world_position.xyz);
    let span = max(fade_ext.fade.y - fade_ext.fade.x, 0.0001);
    let t = clamp((d - fade_ext.fade.x) / span, 0.0, 1.0);
    let opacity = mix(fade_ext.fade.z, fade_ext.fade.w, t);
    var out: FragmentOutput;
    out.color = vec4<f32>(base_color.rgb, opacity);
    return out;
}
