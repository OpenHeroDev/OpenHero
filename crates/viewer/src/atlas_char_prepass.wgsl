// Character Z-prepass and shadow-map alpha-test + player-dissolve shader
// covering `ZPrepass_AtlasBody`, `ZPrepass_AtlasHead`, and `ShadowMap_AtlasBody`.

#import bevy_pbr::{
    pbr_prepass_functions,
    prepass_io,
}
#import viewer::swtor_char_lighting::swtor_player_dissolve_should_discard
#import viewer::swtor_tex::tex_sample
#ifdef BINDLESS
#import bevy_pbr::mesh_bindings::mesh
#endif

struct AtlasCharUniform {
    mode: u32,
    flags: u32,
    region_param: f32,
    skin_detail_smoothing: f32,
    flush_tone: vec4<f32>,
    wrinkle_params: vec4<f32>,
    wrinkle_mult1: vec4<f32>,
    wrinkle_mult2: vec4<f32>,
    scroll_params: vec4<f32>,
    reflection_params: vec4<f32>,
}

#ifdef BINDLESS
struct AtlasCharIndices {
    material: u32,
    ramp_texture: u32,
    ramp_sampler: u32,
    rotation_map_texture: u32,
    rotation_map_sampler: u32,
    gloss_map_texture: u32,
    gloss_map_sampler: u32,
    direction_map_texture: u32,
    direction_map_sampler: u32,
    palette_mask_texture: u32,
    palette_mask_sampler: u32,
    wrinkle_map_texture: u32,
    wrinkle_map_sampler: u32,
    wrinkle_mask_texture: u32,
    wrinkle_mask_sampler: u32,
    animated_texture: u32,
    animated_sampler: u32,
    unused_117: u32,
    unused_118: u32,
    unused_119: u32,
    swtor_lighting_texels: u32,
    swtor_cloud_texture: u32,
    swtor_cloud_sampler: u32,
    swtor_cloud_mask_texture: u32,
    unused_124: u32,
    swtor_local_lights: u32,
    swtor_gobo_atlas_texture: u32,
    swtor_falloff_ramp_texture: u32,
}
@group(#{MATERIAL_BIND_GROUP}) @binding(130)
var<storage> atlas_indices: array<AtlasCharIndices>;
@group(#{MATERIAL_BIND_GROUP}) @binding(131)
var<storage> atlas_materials: array<AtlasCharUniform>;
#else
@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> atlas_ext: AtlasCharUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var rotation_map_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var rotation_map_sampler: sampler;
#endif

fn atlas_prepass_alpha_and_dissolve(in: prepass_io::VertexOutput, is_shadow_pass: bool) {
#ifdef BINDLESS
    let slot = mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    let idx = atlas_indices[slot];
    let atlas_ext = atlas_materials[idx.material];
    let rotation_map_texture = idx.rotation_map_texture;
    let rotation_map_sampler = idx.rotation_map_sampler;
#endif
    // Player-dissolve screen-space dither (`ShadowMap_AtlasBody` fade & `*_fade`).
#ifdef PLAYER_DISSOLVE
    if swtor_player_dissolve_should_discard(in.position.xy, atlas_ext.wrinkle_params.w) {
        discard;
    }
#endif

#ifdef VERTEX_UVS_A
    if (atlas_ext.flags & 1u) != 0u {
        let rot = tex_sample(rotation_map_texture, rotation_map_sampler, in.uv);
        if atlas_ext.mode == 0u {
            // `ZPrepass_AtlasBody` / `ShadowMap_AtlasBody`:
            // opacity = saturate((1.0 - rot.r) * 2.0), clipped at 0.5.
            let opacity = clamp((1.0 - rot.r) * 2.0, 0.0, 1.0);
            if (is_shadow_pass || atlas_ext.region_param > 0.5) && opacity < 0.5 {
                discard;
            }
        } else if atlas_ext.mode == 1u {
            // `ZPrepass_AtlasHead`: unconditional opacity = saturate((1.0 - rot.r) * 2.0) < 0.5.
            let opacity = clamp((1.0 - rot.r) * 2.0, 0.0, 1.0);
            if opacity < 0.5 {
                discard;
            }
        } else {
            // `HighQualityCharacter`: `1.0 - rot.r < AlphaRef`.
            let opacity = 1.0 - rot.r;
            if opacity < atlas_ext.wrinkle_params.z {
                discard;
            }
        }
    }
#endif

    pbr_prepass_functions::prepass_alpha_discard(in);
}

#ifdef PREPASS_FRAGMENT
@fragment
fn fragment(
    in: prepass_io::VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> prepass_io::FragmentOutput {
    atlas_prepass_alpha_and_dissolve(in, false);

    var out: prepass_io::FragmentOutput;
#ifdef UNCLIPPED_DEPTH_ORTHO_EMULATION
    out.frag_depth = in.unclipped_depth;
#endif
#ifdef NORMAL_PREPASS
    out.normal = vec4<f32>(normalize(in.world_normal) * 0.5 + vec3<f32>(0.5), 1.0);
#endif
#ifdef MOTION_VECTOR_PREPASS
    out.motion_vector = pbr_prepass_functions::calculate_motion_vector(
        in.world_position,
        in.previous_world_position,
    );
#endif
    return out;
}
#else
@fragment
fn fragment(in: prepass_io::VertexOutput) {
    atlas_prepass_alpha_and_dissolve(in, true);
}
#endif
