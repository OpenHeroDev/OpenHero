// Character Z-prepass and shadow-map alpha-test + player-dissolve shader
// covering `ZPrepass_AtlasBody`, `ZPrepass_AtlasHead`, and `ShadowMap_AtlasBody`.

#import bevy_pbr::{
    pbr_prepass_functions,
    prepass_io,
}
#import viewer::swtor_char_lighting::swtor_player_dissolve_should_discard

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

@group(#{MATERIAL_BIND_GROUP}) @binding(100)
var<uniform> atlas_ext: AtlasCharUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(103)
var rotation_map_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(104)
var rotation_map_sampler: sampler;

fn atlas_prepass_alpha_and_dissolve(in: prepass_io::VertexOutput, is_shadow_pass: bool) {
    // Player-dissolve screen-space dither (`ShadowMap_AtlasBody` fade & `*_fade`).
#ifdef PLAYER_DISSOLVE
    if swtor_player_dissolve_should_discard(in.position.xy, atlas_ext.wrinkle_params.w) {
        discard;
    }
#endif

#ifdef VERTEX_UVS_A
    if (atlas_ext.flags & 1u) != 0u {
        let rot = textureSample(rotation_map_texture, rotation_map_sampler, in.uv);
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
