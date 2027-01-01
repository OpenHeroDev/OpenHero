// Character / UVSPACE, planar, cylindrical, and 3D volume projector decal shader for OpenHero FX.
//
// The client's projection effects weight each layer on its own:
//
//   weight  = saturate(dot(n, v) * (facing - edge) + edge) * box * angle
//   layer   = texture * colour
//
// `dot(n, v)` is the signed dot in projector space, so a surface turned away
// from the projector goes to `edge` and one facing it goes to `facing`. `box`
// feathers the last quarter of the projector volume, and `angle` ramps on the
// surface normal's angle to the projector axis.
//
// The client combines the two layers in three ways, and each carries its own
// discard test:
//
//   ADD         out   = layer0 + layer1, alpha included
//               clip  = luminance(out) < 1/128
//   ALPHABLEND  a1    = alpha1 * weight1
//               out   = layer0 * (1 - a1) + layer1 * a1
//               out.a = alpha0 * (1 - a1) + a1
//               clip  = out.a < 1/128
//   MULT        out   = layer0 * layer1, alpha included
//               clip  = out.a < 1/128
//
// ADD and ALPHABLEND weight the colour and the alpha of each layer. MULT and a
// projector with one layer weight only the alpha. The alpha never carries the
// layer intensity, because the client keeps that in the layer colour.
//
// The draw's blend state is a separate setting. An additive projector draws
// with source alpha and one, so the shader alpha scales the colour it adds. An
// alpha-blend projector draws with source alpha and inverse source alpha. The
// material's `specialize` sets the first pair.
//
// Supports:
// - Per-layer fresnel and angle weights (`Projection_StaticCube_Planar_ADD`)
// - Smooth outer-25% edge falloff:
//   - `box_falloff == 1u`: 2D UV planar bounds
//   - `box_falloff == 2u`: 3D inverse-projection box
//   - `box_falloff == 3u`: 3D cylindrical volume
//   - `box_falloff & 4u`: the mesh is the area's own surfaces, so the picture's
//     place comes from the surface's position in the projector's box. A
//     cylinder then stands along the box's Z axis, as in the effect data.
// - Optional 4-stop GPU hue ramp
// - Dual-layer compositing (`Projection_Dual_Planar_ADD`, `ALPHABLEND`, `MULT`)
// - Luminance / alpha discard threshold (1/128)

#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions::main_pass_post_lighting_processing,
    pbr_types::{PbrInput, STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT},
    mesh_view_bindings::view,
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

struct ProjectorDecalUniform {
    fresnel_edge: f32,
    fresnel_facing: f32,
    is_additive: u32,
    intensity: f32,
    project_two_sided: u32,
    box_falloff: u32,
    use_hue_ramp: u32,
    has_layer1: u32,
    hue0: vec4<f32>,
    hue1: vec4<f32>,
    hue2: vec4<f32>,
    hue3: vec4<f32>,
    world_to_proj: mat4x4<f32>,
    layer1_blend_mode: u32,
    layer1_use_hue_ramp: u32,
    layer1_intensity: f32,
    _pad1: u32,
    layer1_uv_scale_offset: vec4<f32>,
    layer1_color: vec4<f32>,
    layer1_hue0: vec4<f32>,
    layer1_hue1: vec4<f32>,
    layer1_hue2: vec4<f32>,
    layer1_hue3: vec4<f32>,
    fresnel1: vec4<f32>,
    angle0: vec4<f32>,
    angle1: vec4<f32>,
}

#ifdef BINDLESS
struct ProjectorDecalIndices {
    material: u32,
    layer1_tex: u32,
    layer1_sampler: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var<storage> proj_indices: array<ProjectorDecalIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var<storage> proj_materials: array<ProjectorDecalUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var<uniform> proj_ext: ProjectorDecalUniform;

@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var layer1_tex: texture_2d<f32>;

@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var layer1_sampler: sampler;
#endif

fn eval_hue_4stop(
    rgb: vec3<f32>,
    h0: vec4<f32>,
    h1: vec4<f32>,
    h2: vec4<f32>,
    h3: vec4<f32>,
) -> vec3<f32> {
    let lum = rgb.r * 0.33 + rgb.g * 0.34 + rgb.b * 0.33;
    let t0 = clamp((lum - h0.w) / max(h1.w - h0.w, 0.0001), 0.0, 1.0);
    let t1 = clamp((lum - h1.w) / max(h2.w - h1.w, 0.0001), 0.0, 1.0);
    let t2 = clamp((lum - h2.w) / max(h3.w - h2.w, 0.0001), 0.0, 1.0);
    return mix(mix(h0.rgb, h1.rgb, t0), mix(h2.rgb, h3.rgb, t2), t1);
}

/// Feather over the outer quarter of the projector volume.
fn box_term(local: vec3<f32>) -> f32 {
    let e = clamp(abs(local) * -4.0 + vec3<f32>(4.0), vec3<f32>(0.0), vec3<f32>(1.0));
    return e.x * e.y * e.z;
}

/// `angle = (on, cos(start), cos(stop), 0)`; `nz` is the surface normal along
/// the projector axis, absolute when the projector is two-sided.
fn angle_term(angle: vec4<f32>, nz: f32) -> f32 {
    let span = angle.y - angle.z;
    if angle.x == 0.0 || abs(span) < 0.0001 {
        return 1.0;
    }
    return clamp((nz - angle.z) / span, 0.0, 1.0);
}

// The brightness of a linear colour as the game stores it. The game tests
// stored colours against 1/128, which is almost black. The same number on linear
// light is about a tenth of full brightness on the screen, and testing against
// it cuts the soft edge off a faint glow.
fn stored_luma(linear_rgb: vec3<f32>) -> f32 {
    let stored = pow(max(linear_rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    return dot(stored, vec3<f32>(0.299, 0.587, 0.114));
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
    let proj_idx = proj_indices[slot];
    let proj_ext = proj_materials[proj_idx.material];
#endif
    let box_shape = proj_ext.box_falloff & 3u;
    let on_surfaces = (proj_ext.box_falloff & 4u) != 0u;
    let in_box = (proj_ext.world_to_proj * vec4<f32>(vertex_output.world_position.xyz, 1.0)).xyz;
#ifdef VERTEX_UVS_A
    let mesh_uv = vertex_output.uv;
#else
    // An object without a picture can still be lit (`object_glow`).
    let mesh_uv = vec2<f32>(0.5, 0.5);
#endif
    let picture_uv = select(
        mesh_uv,
        vec2<f32>(0.5 + in_box.x * 0.5, 0.5 - in_box.y * 0.5),
        on_surfaces,
    );
    var base_color = material.base_color;
#ifdef VERTEX_COLORS
    base_color = base_color * vertex_output.color;
#endif
#ifdef VERTEX_UVS_A
    if (material.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
        let uv = (material.uv_transform * vec3<f32>(picture_uv, 1.0)).xy;
#ifdef BINDLESS
        base_color = base_color * textureSample(bindless_textures_2d[mat_idx.base_color_texture], bindless_samplers_filtering[mat_idx.base_color_sampler], uv);
#else
        base_color = base_color * textureSample(base_color_texture, base_color_sampler, uv);
#endif
    }
#endif
    out.color = base_color;

    let n = normalize(vertex_output.world_normal);
    let v = normalize(view.world_position - vertex_output.world_position.xyz);

    // Transform normal and view vector directly by the upper 3x3 of `world_to_proj`
    // (including scale) before normalizing so Fresnel matches projector space, then
    // take absolute Z on the projector axis when two-sided.
    let n_proj_raw = (proj_ext.world_to_proj * vec4<f32>(n, 0.0)).xyz;
    let n_proj_len = length(n_proj_raw);
    let n_proj = select(vec3<f32>(0.0, 0.0, 1.0), n_proj_raw / n_proj_len, n_proj_len > 1e-5);
    let v_proj_raw = (proj_ext.world_to_proj * vec4<f32>(v, 0.0)).xyz;
    let v_proj_len = length(v_proj_raw);
    let v_proj = select(vec3<f32>(0.0, 0.0, 1.0), v_proj_raw / v_proj_len, v_proj_len > 1e-5);
    let ndv = dot(n_proj, v_proj);
    let nz = select(n_proj.z, abs(n_proj.z), proj_ext.project_two_sided != 0u);

    // Volume feather, and the planar form measured in sprite UVs.
    var box = 1.0;
    if box_shape == 1u {
        let local_xy = mesh_uv * 2.0 - vec2<f32>(1.0, 1.0);
        let edge = clamp(abs(local_xy) * -4.0 + vec2<f32>(4.0), vec2<f32>(0.0), vec2<f32>(1.0));
        box = edge.x * edge.y;
    } else if box_shape == 2u {
        box = box_term(in_box);
    } else if box_shape == 3u && on_surfaces {
        let around = clamp((1.0 - dot(in_box.xy, in_box.xy)) * 2.28571, 0.0, 1.0);
        let along = clamp((1.0 - abs(in_box.z)) * 4.0, 0.0, 1.0);
        box = around * along;
    } else if box_shape == 3u {
        let radial = length(in_box.xz);
        let edge_r = clamp((1.0 - radial) * 4.0, 0.0, 1.0);
        let edge_y = clamp((1.0 - abs(in_box.y)) * 4.0, 0.0, 1.0);
        box = edge_r * edge_y;
    }

    // Layer 0.
    let fres0 = clamp(ndv * (proj_ext.fresnel_facing - proj_ext.fresnel_edge) + proj_ext.fresnel_edge, 0.0, 1.0);
    var layer0 = out.color.rgb;
    if proj_ext.use_hue_ramp != 0u {
        layer0 = eval_hue_4stop(layer0, proj_ext.hue0, proj_ext.hue1, proj_ext.hue2, proj_ext.hue3);
    }
    let geom0 = fres0 * box * angle_term(proj_ext.angle0, nz);
    // One layer alone, and two that multiply, are weighted by their alpha only.
    let weigh_colour = proj_ext.has_layer1 != 0u && proj_ext.layer1_blend_mode <= 1u;
    layer0 = layer0 * select(1.0, geom0, weigh_colour) * proj_ext.intensity;
    let layer0_alpha = out.color.a * geom0;

    // Layer 1.
    var layer1 = vec3<f32>(0.0);
    var layer1_alpha = 0.0;
    if proj_ext.has_layer1 != 0u {
        let uv1 = picture_uv * proj_ext.layer1_uv_scale_offset.xy
            + proj_ext.layer1_uv_scale_offset.zw;
#ifdef BINDLESS
        var s1 = textureSample(bindless_textures_2d[proj_idx.layer1_tex], bindless_samplers_filtering[proj_idx.layer1_sampler], uv1);
#else
        var s1 = textureSample(layer1_tex, layer1_sampler, uv1);
#endif
        if proj_ext.layer1_use_hue_ramp != 0u {
            s1 = vec4<f32>(
                eval_hue_4stop(
                    s1.rgb,
                    proj_ext.layer1_hue0,
                    proj_ext.layer1_hue1,
                    proj_ext.layer1_hue2,
                    proj_ext.layer1_hue3,
                ),
                s1.a,
            );
        }
        let fres1 = clamp(ndv * (proj_ext.fresnel1.y - proj_ext.fresnel1.x) + proj_ext.fresnel1.x, 0.0, 1.0);
        // Single-material static-cube planar layer 1 reads layer 0's transformed
        // projector normal (`nz`) for `angle1`; dual-planar shells run separate passes
        // with their own `world_to_proj` and `angle0`.
        let geom1 = fres1 * box * angle_term(proj_ext.angle1, nz);
        layer1 = s1.rgb * proj_ext.layer1_color.rgb
            * select(1.0, geom1, weigh_colour) * proj_ext.layer1_intensity;
        layer1_alpha = s1.a * proj_ext.layer1_color.a * geom1;
    }

    // The three client permutations differ only in this step and in the
    // discard test below it.
    var clip_on_luma = false;
    if proj_ext.has_layer1 != 0u {
        if proj_ext.layer1_blend_mode == 0u {
            // ADD: the two weighted layers sum, alpha included, and the output
            // is clipped by luminance rather than alpha.
            out.color = vec4<f32>(layer0 + layer1, min(layer0_alpha + layer1_alpha, 1.0));
            clip_on_luma = true;
        } else if proj_ext.layer1_blend_mode == 1u {
            // ALPHABLEND: layer 1 goes over the weighted layer 0 by its
            // weighted alpha, in colour and in alpha.
            out.color = vec4<f32>(
                mix(layer0, layer1, layer1_alpha),
                mix(layer0_alpha, 1.0, layer1_alpha),
            );
        } else {
            // MULT: the two weighted layers multiply, alpha included, so the
            // layer stays where both of them are lit.
            out.color = vec4<f32>(layer0 * layer1, layer0_alpha * layer1_alpha);
        }
    } else {
        out.color = vec4<f32>(layer0, layer0_alpha);
    }

    if clip_on_luma {
        if stored_luma(out.color.rgb) < 0.0078125 {
            discard;
        }
    } else {
        let alpha = clamp(out.color.a, 0.0, 1.0);
        out.color = vec4<f32>(out.color.rgb, alpha);
        if alpha < 0.0078125 {
            discard;
        }
    }

    var pbr_input: PbrInput;
    pbr_input.material = material;
    pbr_input.world_position = vertex_output.world_position;
    pbr_input.frag_coord = vertex_output.position;
    pbr_input.is_orthographic = view.clip_from_view[3].w == 1.0;
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
