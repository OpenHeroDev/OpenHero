// The lighting of painted terrain, for materials derived from `Uber` and from
// `TerrainAntiTile`. The two differ in one factor of the specular light.
//
// The shared parts (the ramp, the room light, the shadow and the fog) come from
// `swtor_lighting.wgsl`. The formulas are in `docs/SHADER-LIGHTING-MATH-SPEC.md`.

#define_import_path viewer::swtor_terrain_lighting

#import bevy_pbr::{
    mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
    mesh_view_bindings as view_bindings,
    mesh_view_types,
    pbr_types::PbrInput,
}
#import viewer::swtor_tex::tex_load
#import viewer::swtor_lighting::{
    SWTOR_MIN_RETURN_COLOR,
    SwtorPreparedFog,
    swtor_bloom_alpha,
    swtor_contact_shadow,
    swtor_eval_fog,
    swtor_fetch_directional_shadow_tiered,
    swtor_get_sun_mask,
    swtor_linear_to_srgb,
    swtor_primary_dir_light_index,
    swtor_read_diffuse_tint,
    swtor_resolve_world_room_light,
    swtor_sample_ramp,
    swtor_specular_aa_max_power,
    swtor_srgb_to_linear,
    swtor_world_alpha,
}

// A material's texture and sampler, as `swtor_tex.wgsl` takes them.
#ifdef BINDLESS
alias SwtorTexture = u32;
alias SwtorSampler = u32;
#else
alias SwtorTexture = texture_2d<f32>;
alias SwtorSampler = sampler;
#endif

/// The light on painted terrain, with the lamps' light and the fog already
/// prepared by the caller. Returns linear RGB.
///
/// `diffuse_srgb` is the painted colour in display space, and `gloss` is the
/// gloss map as the game stores it, with the specular colour in RGB and the
/// exponent in alpha. `uber_share` is the share of the ground, from 0 to 1,
/// that is painted with materials derived from `Uber`. Only their specular
/// light fades in shadow.
fn apply_swtor_terrain_lighting(
    in: PbrInput,
    ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
    lamps_srgb: vec3<f32>,
    fog: SwtorPreparedFog,
    N: vec3<f32>,
    V: vec3<f32>,
    diffuse_srgb: vec3<f32>,
    gloss: vec4<f32>,
    uber_share: f32,
    view_z: f32,
) -> vec4<f32> {
    let max_spec_power = swtor_specular_aa_max_power(N);

    let p0 = tex_load(ramp_tex, vec2<i32>(0, 3));
    let room_params = vec4<f32>(p0.x * 4.0, p0.y * 4.0, p0.z * 4.0, p0.w);
    let has_room = room_params.w > 0.5;
    let t6 = fog.t6_row;
    let n_dir = view_bindings::lights.n_directional_lights;

    var lit_srgb = vec3<f32>(0.0);
    // How much of the primary light reaches the surface. Ground the fog hides
    // is not lit, and its smallest colour is the one of ground in full light.
    var visible = 1.0;
    // The two inputs of the bloom amount: the light times the gloss colour,
    // and the specular highlight times `visible`.
    var bloom_light_gloss = vec3<f32>(0.0);
    var bloom_spec_visible = 0.0;

    if !fog.fully_fogged {
        // A room's ramp already holds its front, side and back light, so only
        // ground without room parameters takes the view's ambient light.
        let ambient_srgb = select(
            swtor_linear_to_srgb(view_bindings::lights.ambient_color.rgb * 0.0012),
            vec3<f32>(0.0),
            has_room,
        );
        if n_dir > 0u {
            let quality_tier = select(1u, select(0u, 2u, t6.z > 0.75), t6.z > 0.1);
            let key_idx = swtor_primary_dir_light_index(n_dir);
            let key = &view_bindings::lights.directional_lights[key_idx];
            let global_dir = normalize((*key).direction_to_light);
            let global_casts_shadows =
                ((*key).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
            let room_light =
                swtor_resolve_world_room_light(ramp_tex, t6.w, global_dir, global_casts_shadows);
            let samples_shadows = room_light.w > 0.5;
            let L = room_light.xyz;
            let ndotl = dot(N, L);
            let term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
            let sun_mask = swtor_get_sun_mask();

            visible = term;
            if samples_shadows {
                // Ground that itself faces far away from the light is in
                // shadow, whatever its normal map says. The game weighs the
                // shadow by the light's angle twice.
                let faces_light = dot(normalize(in.world_normal), L) > -0.4;
                visible = select(0.0, term * term, faces_light);
                if visible > 0.0 && sun_mask > 0.0
                        && (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u {
                    var shadow = swtor_fetch_directional_shadow_tiered(
                        key_idx, in.world_position, in.world_normal, view_z, in.frag_coord.xy, quality_tier,
                    );
                    shadow = shadow * swtor_contact_shadow(
                        in.world_position.xyz, L, ndotl, shadow, view_z, in.frag_coord.xy, quality_tier,
                    );
                    visible = visible * shadow;
                }
            }
            visible = visible * sun_mask;

            // Normalize Bevy directional illuminance into SWTOR diffuseLightColor (~0.5..1.5).
            var key_col: vec3<f32>;
            if has_room {
                key_col = swtor_read_diffuse_tint(ramp_tex) * max(room_params.z, 0.25);
            } else {
                key_col = clamp(swtor_linear_to_srgb((*key).color.rgb * 0.00025), vec3<f32>(0.05), vec3<f32>(2.0));
            }
            let light = swtor_sample_ramp(ramp_tex, ramp_samp, ndotl, visible)
                * (1.05 * (0.925 + 0.15 * visible * clamp(ndotl, 0.0, 1.0)))
                * key_col;

            // Phong specular.
            let rdotv = clamp(dot(reflect(-L, N), V), 0.0, 1.0);
            let spec = pow(rdotv, min(gloss.a * 63.0 + 1.0, max_spec_power));
            let light_gloss = light * gloss.rgb;
            let spec_shadow = mix(1.0, clamp(2.0 * visible + 0.3333, 0.0, 1.0), uber_share);
            lit_srgb = diffuse_srgb * light + light_gloss * (spec_shadow * spec);
            bloom_light_gloss = light_gloss;
            bloom_spec_visible = spec * visible;

#ifndef MINSPEC
            // The rim light. The cosine keeps its sign, so ground that the
            // normal map turns away from the camera takes the whole rim.
            let rim_scale = select(1.0, room_params.x, has_room);
            let rim_gloss = clamp(dot(gloss.rgb, vec3<f32>(0.5)), 0.0, 1.0) * 0.6 + 0.15;
            let rim_up = clamp(1.1 - N.y * N.y, 0.0, 1.0);
            let rim_edge = clamp((clamp(1.0 - dot(N, V), 0.0, 1.0) - 0.5) * 2.5, 0.0, 1.0);
            lit_srgb = mix(lit_srgb, light * rim_scale, rim_edge * rim_gloss * rim_up);

            // The sky's highlight.
            let sky_scale = select(0.35, room_params.y, has_room);
            let gloss_sat = clamp(gloss.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
            let rise = normalize(reflect(-V, N)).y * 0.5 + 0.5;
            let sky_keep = 1.0 - 0.6 * dot(gloss_sat, vec3<f32>(0.4, 0.5, 0.1));
            lit_srgb = lit_srgb
                + gloss_sat * light * (sky_keep * pow(abs(rise), gloss.a * 16.0 + 3.0) * sky_scale);
#endif

            lit_srgb = lit_srgb + diffuse_srgb * ambient_srgb;

            // The contrast curve.
            let gamma = 1.08 - 0.13 * ndotl * visible;
            lit_srgb = pow(max(lit_srgb, vec3<f32>(1e-5)), vec3<f32>(gamma));
        } else {
            lit_srgb = diffuse_srgb * max(ambient_srgb, vec3<f32>(0.25));
        }

        // The local lamps' light, worked out by the caller.
        lit_srgb = lit_srgb + lamps_srgb;
    }

    // The distance fog, then the smallest colour, which is larger in light
    // than in shadow.
    var fogged = lit_srgb;
    if t6.y >= 0.5 {
        var fog_val = fog.fog_val;
        if !fog.fog_cached {
            fog_val = swtor_eval_fog(in.world_position.xyz, fog.t2_row, fog.t3_row, fog.t4_row, fog.t5_row, t6);
        }
        fogged = mix(lit_srgb, fog_val.rgb, fog_val.w);
    }
    let final_srgb = clamp(
        fogged + SWTOR_MIN_RETURN_COLOR * (1.5 * visible + 0.75),
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
    let bloom = swtor_bloom_alpha(bloom_light_gloss, bloom_spec_visible);
    return vec4<f32>(
        swtor_srgb_to_linear(final_srgb),
        swtor_world_alpha(in.material.flags, in.material.base_color.a, bloom),
    );
}
