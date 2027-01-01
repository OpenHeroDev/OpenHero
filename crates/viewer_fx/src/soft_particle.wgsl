// Extended particle shader for OpenHero FX billboards.
//
// Matches the retail Particle / ParticleHue / ParticleLit* / ParticleSecondTexture contracts:
// - Alpha and luminance discard thresholds (1/128 = 0.0078125)
// - Depth-buffer soft particle fading with far-distance fade-out (150m to 190m)
// - Optional 3-stop GPU hue ramp using (0.33, 0.34, 0.33) luminance weights
// - Lit particles shaded by the room's ramp, key direction and diffuse colour
// - Bloom intensity multiplier
// - Second mask texture supporting both multiply masking and alpha-erosion dissolve
// - Radial blur feathering, volumetric hemisphere normal curvature, and Fresnel reflection

#import bevy_pbr::{
    pbr_types::{PbrInput, STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT},
    mesh_bindings::mesh,
    mesh_functions,
    mesh_view_bindings::view,
    forward_io::FragmentOutput,
    pbr_functions::main_pass_post_lighting_processing,
    view_transformations::{depth_ndc_to_view_z, position_world_to_clip},
}
#ifdef BINDLESS
#import bevy_pbr::pbr_bindings::{material_indices, material_array}
#import bevy_render::bindless::{
    bindless_samplers_filtering,
    bindless_textures_2d,
}
#else
#import bevy_pbr::pbr_bindings::{material, base_color_texture, base_color_sampler}
#endif

#ifdef DEPTH_PREPASS
#import bevy_pbr::prepass_utils::prepass_depth
#endif
#ifdef PARTICLE_LIT
#import viewer::swtor_tex::{tex_level, tex_load}
#endif

struct SoftParticleUniform {
    max_depth: f32,
    is_additive: u32,
    sharpness: f32,
    blur_factor: f32,
    normal_curvature: f32,
    reflect_strength: f32,
    // 0 = none, 1 = multiply mask, 2 = alpha-erosion dissolve (`mask.r < erode_threshold`)
    has_mask: u32,
    tex2_atlassed: u32,
    mask_uv_scale: vec2<f32>,
    mask_uv_offset: vec2<f32>,
    // Optional 4-stop GPU hue ramp (RGB in .xyz, luminance stop position in .w).
    hue0: vec4<f32>,
    hue1: vec4<f32>,
    hue2: vec4<f32>,
    hue3: vec4<f32>,
    use_hue_ramp: u32,
    bloom_gain: f32,
    erode_threshold: f32,
    lit_intensity: f32,
    instance_count: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

#ifdef BINDLESS
struct SoftParticleIndices {
    material: u32,
    mask_texture: u32,
    mask_sampler: u32,
    instance_data: u32,
    room_ramp: u32,
    room_ramp_sampler: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(106)
var<storage> soft_indices: array<SoftParticleIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(107)
var<storage> soft_materials: array<SoftParticleUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> soft_ext: SoftParticleUniform;

@group(#{MATERIAL_BIND_GROUP}) @binding(101)
var mask_texture: texture_2d<f32>;

@group(#{MATERIAL_BIND_GROUP}) @binding(102)
var mask_sampler: sampler;

@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var instance_data: texture_2d<f32>;

#ifdef PARTICLE_LIT
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var room_ramp: texture_2d<f32>;

@group(#{MATERIAL_BIND_GROUP}) @binding(105)
var room_ramp_sampler: sampler;
#endif
#endif

struct Vertex {
    @builtin(vertex_index) vertex_index: u32,
    @builtin(instance_index) instance_index: u32,
#ifdef VERTEX_POSITIONS
    @location(0) position: vec3<f32>,
#endif
#ifdef VERTEX_NORMALS
    @location(1) normal: vec3<f32>,
#endif
#ifdef VERTEX_UVS_A
    @location(2) uv: vec2<f32>,
#endif
#ifdef VERTEX_UVS_B
    @location(3) uv_b: vec2<f32>,
#endif
#ifdef VERTEX_TANGENTS
    @location(4) tangent: vec4<f32>,
#endif
#ifdef VERTEX_COLORS
    @location(5) color: vec4<f32>,
#endif
};

struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    // The place on the quad, from -1 to 1 on both axes.
    @location(3) corner: vec2<f32>,
    @location(4) @interpolate(flat) instance_index: u32,
    @location(5) color: vec4<f32>,
    // The mask level under which this particle is cut away.
    @location(6) @interpolate(flat) erode_threshold: f32,
}

@vertex
fn vertex(vertex_in: Vertex) -> Varyings {
    var out: Varyings;
    out.color = vec4<f32>(1.0);
    out.world_normal = vec3<f32>(0.0, 1.0, 0.0);
    out.instance_index = vertex_in.instance_index;
#ifdef BINDLESS
    let v_slot = mesh[vertex_in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let v_soft_idx = soft_indices[v_slot];
    let soft_ext = soft_materials[v_soft_idx.material];
#endif

    if soft_ext.instance_count > 0u {
        // The vertex number counts from the start of the GPU buffer, which
        // this mesh shares with others, so the mesh's own start is taken off.
        let vertex_id =
            vertex_in.vertex_index - mesh[vertex_in.instance_index].first_vertex_index;
        let inst_id = vertex_id / 4u;
        if inst_id >= soft_ext.instance_count {
            out.position = vec4<f32>(2.0, 2.0, 2.0, 1.0);
            return out;
        }
        let corner_id = vertex_id % 4u;
        let row = i32(inst_id);
#ifdef BINDLESS
        let inst_tex = v_soft_idx.instance_data;
        let t0 = textureLoad(bindless_textures_2d[inst_tex], vec2<i32>(0, row), 0);
        let t1 = textureLoad(bindless_textures_2d[inst_tex], vec2<i32>(1, row), 0);
        let t2 = textureLoad(bindless_textures_2d[inst_tex], vec2<i32>(2, row), 0);
        let t3 = textureLoad(bindless_textures_2d[inst_tex], vec2<i32>(3, row), 0);
        let t4 = textureLoad(bindless_textures_2d[inst_tex], vec2<i32>(4, row), 0);
#else
        let t0 = textureLoad(instance_data, vec2<i32>(0, row), 0);
        let t1 = textureLoad(instance_data, vec2<i32>(1, row), 0);
        let t2 = textureLoad(instance_data, vec2<i32>(2, row), 0);
        let t3 = textureLoad(instance_data, vec2<i32>(3, row), 0);
        let t4 = textureLoad(instance_data, vec2<i32>(4, row), 0);
#endif

        var cx = -1.0;
        var cy = -1.0;
        var uv = vec2<f32>(t3.x, t3.w);
        if corner_id == 1u {
            cx = 1.0;
            cy = -1.0;
            uv = vec2<f32>(t3.z, t3.w);
        } else if corner_id == 2u {
            cx = 1.0;
            cy = 1.0;
            uv = vec2<f32>(t3.z, t3.y);
        } else if corner_id == 3u {
            cx = -1.0;
            cy = 1.0;
            uv = vec2<f32>(t3.x, t3.y);
        }

        let world_pos = t0.xyz + t1.xyz * (cx - t0.w) + t2.xyz * (cy - t1.w);
        out.world_position = vec4<f32>(world_pos, 1.0);
        out.position = position_world_to_clip(world_pos);
        out.corner = vec2<f32>(cx, cy);
        out.erode_threshold = t2.w;
#ifdef VERTEX_NORMALS
        let cross_n = cross(t1.xyz, t2.xyz);
        let n_len_sq = dot(cross_n, cross_n);
        out.world_normal = select(vec3<f32>(0.0, 1.0, 0.0), cross_n * inverseSqrt(n_len_sq), n_len_sq > 1e-12);
#endif
#ifdef VERTEX_UVS_A
        out.uv = uv;
#endif
#ifdef VERTEX_COLORS
        out.color = t4;
#endif
        return out;
    }

    let world_from_local = mesh_functions::get_world_from_local(vertex_in.instance_index);
#ifdef VERTEX_NORMALS
    out.world_normal = mesh_functions::mesh_normal_local_to_world(
        vertex_in.normal,
        vertex_in.instance_index,
    );
#endif
#ifdef VERTEX_POSITIONS
    out.world_position = mesh_functions::mesh_position_local_to_world(
        world_from_local,
        vec4<f32>(vertex_in.position, 1.0),
    );
    out.position = position_world_to_clip(out.world_position.xyz);
#endif
#ifdef VERTEX_UVS_A
    out.uv = vertex_in.uv;
#endif
#ifdef VERTEX_COLORS
    out.color = vertex_in.color;
#endif
    out.erode_threshold = soft_ext.erode_threshold;
    return out;
}

// The brightness of a linear colour as the game stores it. The game tests
// stored colours against 1/128, which is almost black. The same number on linear
// light is about a tenth of full brightness on the screen, and testing against
// it cuts the soft edge off a faint glow.
fn stored_luma(linear_rgb: vec3<f32>) -> f32 {
    let stored = pow(max(linear_rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    return dot(stored, vec3<f32>(0.299, 0.587, 0.114));
}

fn eval_particle_hue(rgb: vec3<f32>, soft_ext: SoftParticleUniform) -> vec3<f32> {
    let lum = rgb.r * 0.33 + rgb.g * 0.34 + rgb.b * 0.33;
    let span0 = max(soft_ext.hue1.w - soft_ext.hue0.w, 0.0001);
    let span1 = max(soft_ext.hue2.w - soft_ext.hue1.w, 0.0001);
    let span2 = max(soft_ext.hue3.w - soft_ext.hue2.w, 0.0001);
    let t0 = clamp((lum - soft_ext.hue0.w) / span0, 0.0, 1.0);
    let t1 = clamp((lum - soft_ext.hue1.w) / span1, 0.0, 1.0);
    let t2 = clamp((lum - soft_ext.hue2.w) / span2, 0.0, 1.0);
    let c01 = mix(soft_ext.hue0.rgb, soft_ext.hue1.rgb, t0);
    let c02 = mix(c01, soft_ext.hue2.rgb, t1);
    if soft_ext.hue3.w > soft_ext.hue2.w + 0.0001 {
        return mix(c02, soft_ext.hue3.rgb, t2);
    }
    return c02;
}

@fragment
fn fragment(
    vertex_output: Varyings,
) -> FragmentOutput {
#ifdef BINDLESS
    let slot = mesh[vertex_output.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let mat_idx = material_indices[slot];
    let material = material_array[mat_idx.material];
    let soft_idx = soft_indices[slot];
    let soft_ext = soft_materials[soft_idx.material];
#endif
    var pbr_input: PbrInput;
    pbr_input.material = material;
    pbr_input.world_position = vertex_output.world_position;
    pbr_input.world_normal = vertex_output.world_normal;
    pbr_input.N = vertex_output.world_normal;
    pbr_input.frag_coord = vertex_output.position;
    pbr_input.is_orthographic = view.clip_from_view[3].w == 1.0;

    var out: FragmentOutput;
    var base_color = material.base_color;
#ifdef VERTEX_COLORS
    base_color = base_color * vertex_output.color;
#endif

    // Sample base_color_texture at most once; when `use_hue_ramp` is active,
    // the ramp reads the raw texel before multiplying by material and vertex color.
    var has_sampled_texel = false;
#ifdef VERTEX_UVS_A
    if (material.flags & STANDARD_MATERIAL_FLAGS_BASE_COLOR_TEXTURE_BIT) != 0u {
        let uv = (material.uv_transform * vec3<f32>(vertex_output.uv, 1.0)).xy;
#ifdef BINDLESS
        let texel = textureSample(bindless_textures_2d[mat_idx.base_color_texture], bindless_samplers_filtering[mat_idx.base_color_sampler], uv);
#else
        let texel = textureSample(base_color_texture, base_color_sampler, uv);
#endif
        has_sampled_texel = true;
#ifdef PARTICLE_HUE
        var ramped = eval_particle_hue(texel.rgb, soft_ext) * material.base_color.rgb;
#ifdef VERTEX_COLORS
        ramped = ramped * vertex_output.color.rgb;
#endif
        out.color = vec4<f32>(ramped, base_color.a * texel.a);
#else
        out.color = base_color * texel;
#endif
    }
#endif
    if !has_sampled_texel {
#ifdef PARTICLE_HUE
        out.color = vec4<f32>(eval_particle_hue(base_color.rgb, soft_ext), base_color.a);
#else
        out.color = base_color;
#endif
    }

#ifdef PARTICLE_MASK
    // GPU second mask texture sampling (multiply mask or alpha-erosion dissolve).
    let is_atlassed = (soft_ext.tex2_atlassed & 1u) != 0u;
    let is_anim_blend = (soft_ext.tex2_atlassed & 2u) != 0u;
    let mask_uv = select(
        vertex_output.uv,
        vertex_output.uv * soft_ext.mask_uv_scale + soft_ext.mask_uv_offset,
        is_atlassed,
    );
#ifdef BINDLESS
    var m = textureSample(bindless_textures_2d[soft_idx.mask_texture], bindless_samplers_filtering[soft_idx.mask_sampler], mask_uv);
    if is_atlassed && is_anim_blend {
        let next_uv = vec2<f32>(
            fract(mask_uv.x + soft_ext.mask_uv_scale.x),
            mask_uv.y,
        );
        let m_next = textureSample(bindless_textures_2d[soft_idx.mask_texture], bindless_samplers_filtering[soft_idx.mask_sampler], next_uv);
        m = mix(m, m_next, 0.5);
    }
#else
    var m = textureSample(mask_texture, mask_sampler, mask_uv);
    if is_atlassed && is_anim_blend {
        let next_uv = vec2<f32>(
            fract(mask_uv.x + soft_ext.mask_uv_scale.x),
            mask_uv.y,
        );
        let m_next = textureSample(mask_texture, mask_sampler, next_uv);
        m = mix(m, m_next, 0.5);
    }
#endif
    if soft_ext.has_mask == 2u {
        if m.r < vertex_output.erode_threshold {
            discard;
        }
    } else {
        let mask_val = clamp(max(m.a, max(m.r, max(m.g, m.b))), 0.0, 1.0);
        if soft_ext.is_additive == 1u {
            out.color = vec4<f32>(out.color.rgb * mask_val, out.color.a * mask_val);
        } else {
            out.color.a *= mask_val;
        }
    }
#endif

    // Standard Particle alpha and luminance discard (1/128 = 0.0078125).
    if out.color.a < 0.0078125 {
        discard;
    }
    if soft_ext.is_additive != 0u && stored_luma(out.color.rgb) < 0.0078125 {
        discard;
    }

#ifdef PARTICLE_LIT
    // The normal faces the camera in the middle of the quad and leans to the
    // side of the quad towards its edge, by the file's curvature.
#ifdef BINDLESS
    let room_ramp = soft_idx.room_ramp;
    let room_ramp_sampler = soft_idx.room_ramp_sampler;
#endif
    let corner = vertex_output.corner;
    let cam_right = vec3<f32>(view.view_from_world[0].x, view.view_from_world[1].x, view.view_from_world[2].x);
    let cam_up = vec3<f32>(view.view_from_world[0].y, view.view_from_world[1].y, view.view_from_world[2].y);
    let to_edge = length(corner);
    let sideways = (cam_right * corner.x + cam_up * corner.y) / max(to_edge, 0.0001);
    let to_eye = normalize(view.world_position - vertex_output.world_position.xyz);
    let bent_n = normalize(mix(to_eye, sideways, to_edge * soft_ext.normal_curvature));
    // The room's ramp holds the lit colours in its third row and the light's
    // strength, colour and direction in its last.
    let key_dir = normalize(tex_load(room_ramp, vec2<i32>(7, 3)).xyz * 2.0 - 1.0 + vec3<f32>(0.0, 0.00001, 0.0));
    let ramp_u = dot(bent_n, key_dir) * 0.484375 + 0.5;
    let ramp = tex_level(room_ramp, room_ramp_sampler, vec2<f32>(ramp_u, 0.625), 0.0).rgb;
    let key_colour = tex_load(room_ramp, vec2<i32>(1, 3)).rgb * tex_load(room_ramp, vec2<i32>(0, 3)).z * 4.0;
    // The game multiplies stored values, which is the same as multiplying the
    // linear values by the light's own linear value.
    let light = ramp * key_colour * soft_ext.lit_intensity;
    let lit_rgb = out.color.rgb * pow(max(light, vec3<f32>(0.0)), vec3<f32>(2.2));
    if stored_luma(lit_rgb) < 0.0078125 {
        discard;
    }
    out.color = vec4<f32>(lit_rgb, out.color.a);
#endif

    // Subtle Fresnel sky reflection sheen when `.Reflect=true`.
    if soft_ext.reflect_strength > 0.001 {
        let centered = (vertex_output.uv - vec2<f32>(0.5, 0.5)) * 2.0;
        let rim = clamp(length(centered), 0.0, 1.0);
        let fresnel = pow(rim, 2.2) * soft_ext.reflect_strength;
        out.color = vec4<f32>(
            out.color.rgb + vec3<f32>(0.28, 0.34, 0.45) * fresnel * out.color.a,
            out.color.a,
        );
    }

    // Bloom material multiplier and additive fog attenuation (* 0.75).
    out.color = vec4<f32>(out.color.rgb * max(soft_ext.bloom_gain, 0.01), out.color.a);
    let pre_fog = out.color;
    let post_fog = main_pass_post_lighting_processing(pbr_input, out.color);
    if soft_ext.is_additive != 0u {
        out.color = mix(pre_fog, post_fog, 0.75);
    } else {
        out.color = post_fog;
    }

    // Radial edge feathering when `.BlurFactor > 0`.
    if soft_ext.blur_factor > 0.001 {
        let d = length(vertex_output.uv - vec2<f32>(0.5, 0.5));
        let inner = max(0.5 - clamp(soft_ext.blur_factor * 0.06, 0.05, 0.44), 0.05);
        let blur_fade = 1.0 - smoothstep(inner, 0.5, d);
        if soft_ext.is_additive == 1u {
            out.color = vec4<f32>(out.color.rgb * blur_fade, out.color.a * blur_fade);
        } else {
            out.color.a *= blur_fade;
        }
    }

#ifdef DEPTH_PREPASS
    if soft_ext.max_depth > 0.0001 {
        let scene_ndc = prepass_depth(vertex_output.position, 0u);
        let scene_z = depth_ndc_to_view_z(scene_ndc);
        let frag_z = depth_ndc_to_view_z(vertex_output.position.z);
        // View-space Z is negative in front of the camera, so a surface behind
        // the particle has a more negative Z (`frag_z > scene_z`).
        let depth_diff = max(frag_z - scene_z, 0.0);
        let raw_fade = clamp(depth_diff / soft_ext.max_depth, 0.0, 1.0);
        let soft_fade = pow(raw_fade, max(soft_ext.sharpness, 0.05));
        // Beyond 150m to 190m from camera, blend soft-particle attenuation back to 1.0.
        let view_dist = abs(frag_z);
        let far_relax = clamp((view_dist - 150.0) * 0.025, 0.0, 1.0);
        let fade = mix(soft_fade, 1.0, far_relax);
        if soft_ext.is_additive == 1u {
            out.color = vec4<f32>(out.color.rgb * fade, out.color.a * fade);
        } else {
            out.color.a *= fade;
        }
    }
#endif

    return out;
}
