// Force Ghost & Stealth 3D character shader for OpenHero.
//
// In Force Ghost capture mode (`render_mode == 0`), renders the actor's
// diffuse color into `.rgb` and `min(transparency, glossMap.a)` mask into `.a`
// for the screen-space separable Gaussian blur + alpha-blended post-composite
// pass (falling back to diffuse when `glossMap.a <= 0`).
// In Stealth mode (`render_mode == 1`), renders translucent stealth directly.

#import bevy_pbr::{
    pbr_fragment::pbr_input_from_standard_material,
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions::{alpha_discard, main_pass_post_lighting_processing},
    mesh_view_bindings::view,
}
#import viewer::swtor_tex::tex_sample
#ifdef BINDLESS
#import bevy_pbr::mesh_bindings::mesh
#endif

struct ForceGhostUniform {
    // Spectral tint RGB in .xyz, intensity in .w.
    hue: vec4<f32>,
    blend_control: f32,
    transparency: f32,
    gaussian_sigma: f32,
    sample_count: u32,
    has_gloss_map: u32,
    /// `0` = Force Ghost offscreen capture (`glossMap.a` masking), `1` = direct Stealth translucency.
    render_mode: u32,
    _pad1: u32,
    _pad2: u32,
}

#ifdef BINDLESS
struct ForceGhostIndices {
    material: u32,
    gloss_map_tex: u32,
    gloss_map_sampler: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var<storage> ghost_indices: array<ForceGhostIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var<storage> ghost_materials: array<ForceGhostUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> ghost_ext: ForceGhostUniform;

@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var gloss_map_tex: texture_2d<f32>;

@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var gloss_map_sampler: sampler;
#endif

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    let pbr_input = pbr_input_from_standard_material(vertex_output, is_front);
    let base = alpha_discard(pbr_input.material, pbr_input.material.base_color);
    var out: FragmentOutput;
#ifdef BINDLESS
    let slot = mesh[vertex_output.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let ghost_idx = ghost_indices[slot];
    let ghost_ext = ghost_materials[ghost_idx.material];
    let gloss_map_tex = ghost_idx.gloss_map_tex;
    let gloss_map_sampler = ghost_idx.gloss_map_sampler;
#endif

    var gloss_alpha = ghost_ext.transparency * base.a;
    var has_gloss_alpha = true;
#ifdef VERTEX_UVS
    if ghost_ext.has_gloss_map != 0u {
        let g = tex_sample(gloss_map_tex, gloss_map_sampler, vertex_output.uv);
        has_gloss_alpha = g.a > 0.0;
        gloss_alpha = min(ghost_ext.transparency, g.a) * base.a;
    }
#endif

    if ghost_ext.render_mode == 0u {
        // Offscreen Force Ghost capture target: diffuse RGB + `min(transparency, glossMap.a)` mask.
        out.color = vec4<f32>(base.rgb, clamp(gloss_alpha, 0.0, 1.0));
        out.color = main_pass_post_lighting_processing(pbr_input, out.color);
        return out;
    }

    // Direct stealth translucency on main camera layer, falling back to diffuse when `gloss.a <= 0`.
    let n = normalize(vertex_output.world_normal);
    let v = normalize(view.world_position - vertex_output.world_position.xyz);
    let ndv = clamp(abs(dot(n, v)), 0.0, 1.0);
    let rim = pow(1.0 - ndv, 1.8);
    let lum = dot(base.rgb, vec3<f32>(0.33, 0.34, 0.33));
    let spectral = ghost_ext.hue.rgb * (0.45 + 0.85 * lum + 0.9 * rim) * ghost_ext.hue.w;
    let blended = select(
        base.rgb,
        mix(base.rgb, spectral, clamp(ghost_ext.blend_control, 0.0, 1.0)),
        has_gloss_alpha,
    );
    let alpha = select(
        clamp(ghost_ext.transparency * (0.35 + 0.65 * rim), 0.05, 0.95) * base.a,
        clamp(gloss_alpha * (0.35 + 0.65 * rim), 0.0, 0.95),
        has_gloss_alpha,
    );

    out.color = vec4<f32>(blended, alpha);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
