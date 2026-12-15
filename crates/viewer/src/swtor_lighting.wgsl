// Shared SWTOR Shader Model 3.0 lighting math for OpenHero.
//
// Implements the exact gamma-space ramp lighting, Phong specular, stylized rim
// light, hemisphere sky reflection, per-pixel contrast curve, and additive
// local light formulas documented in `docs/SHADER-LIGHTING-MATH-SPEC.md`.

#define_import_path viewer::swtor_lighting

#import bevy_pbr::{
    clustered_forward as clustering,
    mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
    mesh_view_bindings as view_bindings,
    mesh_view_types,
    pbr_types::PbrInput,
    shadow_sampling,
    shadows,
}

const SWTOR_MIN_RETURN_COLOR: vec3<f32> = vec3<f32>(0.005882, 0.005882, 0.005882);

fn swtor_linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let clamped = max(c, vec3<f32>(0.0));
    let lo = clamped * 12.92;
    let hi = 1.055 * pow(clamped, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, clamped <= vec3<f32>(0.0031308));
}

fn swtor_srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let clamped = max(c, vec3<f32>(0.0));
    let lo = clamped / 12.92;
    let hi = pow((clamped + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, clamped <= vec3<f32>(0.04045));
}

/// Recovers SWTOR gloss color (`rgb`) and gloss exponent channel (`a` in 0..1)
/// from Bevy's `PbrInput` metallic-roughness parameters.
fn swtor_extract_gloss(pbr_input: PbrInput) -> vec4<f32> {
    let gloss_a = clamp((1.0 - pbr_input.material.perceptual_roughness) / 0.85, 0.0, 1.0);
    let metallic = clamp(pbr_input.material.metallic, 0.0, 1.0);
    // Keep matte non-metallic surfaces (bark, stone, grass, robes, skin) free
    // of artificial specular floor so sky reflection and rim do not wash them out.
    let spec_strength = clamp(mix(gloss_a * 0.20, 0.72, metallic), 0.0, 0.85);
    let base_srgb = swtor_linear_to_srgb(pbr_input.material.base_color.rgb);
    let gloss_rgb = mix(vec3<f32>(spec_strength), base_srgb * spec_strength, metallic * 0.65);
    return vec4<f32>(gloss_rgb, gloss_a);
}

/// Reads the shared 64x4 SWTOR ramp texture at the exact shader UV:
/// `u = ndotl * 0.484375 + 0.5`, `v = shadow * 0.5 + 0.25`.
fn swtor_sample_ramp(
    ramp_tex: texture_2d<f32>,
    ramp_samp: sampler,
    ndotl: f32,
    shadow: f32,
) -> vec3<f32> {
    let u = clamp(ndotl * 0.484375 + 0.5, 0.015625, 0.984375);
    // Row 0 (center v = 0.125) holds the shadowed ramp, row 1 (v = 0.375) holds
    // the mid-shadow ramp, row 2 (v = 0.625) holds the fully lit ramp, and
    // row 3 holds packed room parameters.
    let v = (clamp(shadow, 0.0, 1.0) * 2.0 + 0.5) / 4.0;
    return textureSampleLevel(ramp_tex, ramp_samp, vec2<f32>(u, v), 0.0).rgb;
}

/// Reads packed room lighting parameters from row 3 of the shared 64x4 ramp image:
/// `x` = rim strength (`advEnviroLightingParams.y`),
/// `y` = hemisphere sky reflection (`advEnviroLightingParams.z`),
/// `z` = diffuse light multiplier, `w` = 1.0 if custom room ramp is loaded.
fn swtor_read_room_params(ramp_tex: texture_2d<f32>) -> vec4<f32> {
    let p = textureLoad(ramp_tex, vec2<i32>(0, 3), 0);
    return vec4<f32>(p.x * 4.0, p.y * 4.0, p.z * 4.0, p.w);
}

/// Reads the room's primary diffuse light tint from texel `(1, 3)` of the ramp image.
fn swtor_read_diffuse_tint(ramp_tex: texture_2d<f32>) -> vec3<f32> {
    let c = textureLoad(ramp_tex, vec2<i32>(1, 3), 0);
    return max(c.rgb, vec3<f32>(0.05));
}

/// Evaluates SWTOR's `Uber#firstPass` lighting for the primary directional light.
fn swtor_uber_directional(
    N: vec3<f32>,
    V: vec3<f32>,
    L: vec3<f32>,
    shadow_vis: f32,
    diffuse_srgb: vec3<f32>,
    gloss: vec4<f32>,
    diffuse_light_color: vec3<f32>,
    ambient_srgb: vec3<f32>,
    rim_scale: f32,
    sky_refl_scale: f32,
    spec_power_scale: f32,
    apply_contrast_gamma: bool,
    ramp_tex: texture_2d<f32>,
    ramp_samp: sampler,
) -> vec3<f32> {
    let ndotl = dot(N, L);
    let term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
    let shadow_term = shadow_vis * term;

    let ramp_col = swtor_sample_ramp(ramp_tex, ramp_samp, ndotl, shadow_term) * 1.05;
    let light_boost = shadow_term * 0.15 * clamp(ndotl, 0.0, 1.0) + 0.925;
    let base_light = ramp_col * light_boost * diffuse_light_color;

    // Phong specular (`Uber`: `G.a * 63 + 1`, characters: `G.a * 64 + 1`).
    let spec_shadow = clamp(shadow_term * 2.0 + 0.3333, 0.0, 1.0);
    let R = reflect(-L, N);
    let rdotv = clamp(dot(R, V), 0.0, 1.0);
    let spec_power = gloss.a * spec_power_scale + 1.0;
    let spec_term = pow(rdotv, spec_power);
    let spec = base_light * (spec_shadow * gloss.rgb) * spec_term;

    var lit = diffuse_srgb * base_light + spec;

    // Stylized rim light (`Uber#firstPass`).
    let ndotv = dot(N, V);
    let rim_gloss = clamp(dot(gloss.rgb, vec3<f32>(0.5)), 0.0, 1.0) * 0.6 + 0.06;
    let rim_up = clamp(1.1 - N.y * N.y, 0.0, 1.0);
    let rim_fresnel = clamp((0.5 - abs(ndotv)) * 2.5, 0.0, 1.0);
    let rim_factor = select(0.0, rim_fresnel * rim_gloss * rim_up, abs(ndotv) <= 1.0);
    lit = mix(lit, base_light * rim_scale, rim_factor);

    // Hemisphere sky reflection (`advEnviroLightingParams.z`).
    let VR = reflect(-V, N);
    let sky_y = normalize(VR).y * 0.5 + 0.5;
    let sky_power = gloss.a * 16.0 + 3.0;
    let gloss_sat = clamp(gloss.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let gloss_att = 1.0 - dot(gloss_sat, vec3<f32>(0.4, 0.5, 0.1)) * 0.6;
    lit = lit + base_light * gloss_att * gloss_sat * pow(abs(sky_y), sky_power) * sky_refl_scale;

    // Ambient fill.
    lit = lit + diffuse_srgb * ambient_srgb;

    // Dynamic per-pixel contrast curve (`Uber` and `TerrainAntiTile`).
    if apply_contrast_gamma {
        let gamma = 1.08 - 0.13 * (ndotl * shadow_term);
        lit = pow(max(lit, vec3<f32>(1e-5)), vec3<f32>(gamma));
    }

    return lit;
}

/// Evaluates one SWTOR additive local light (`Uber` non-firstPass).
fn swtor_uber_local_light(
    N: vec3<f32>,
    V: vec3<f32>,
    L: vec3<f32>,
    atten: f32,
    shadow_vis: f32,
    diffuse_srgb: vec3<f32>,
    gloss: vec4<f32>,
    light_color_srgb: vec3<f32>,
    spec_power_scale: f32,
    apply_contrast_gamma: bool,
    ramp_tex: texture_2d<f32>,
    ramp_samp: sampler,
) -> vec3<f32> {
    if atten < 0.0078125 {
        return vec3<f32>(0.0);
    }
    let ndotl = dot(N, L);
    let term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
    let shadow_term = shadow_vis * term;

    // Local `.lit` lamps in SWTOR carry their own illumination ramp (baked into
    // `light_color_srgb` from `lamp.profile`). Use a gentle 0.10 back-fill so
    // overlapping atrium lamps do not wash out shadows behind walls.
    let lamp_ramp = mix(0.10, 1.0, clamp(ndotl * 0.5 + 0.5, 0.0, 1.0));
    let wrap_back = clamp(clamp(-0.25 - ndotl, 0.0, 1.0) + shadow_term, 0.0, 1.0) * 0.45;
    let light_boost = 0.5 + shadow_term * 0.15 * clamp(ndotl, 0.0, 1.0) + wrap_back;
    let eff_light = vec3<f32>(lamp_ramp * 1.05 * light_boost) * light_color_srgb * atten;

    if dot(vec3<f32>(1.0), eff_light) < 0.0078125 {
        return vec3<f32>(0.0);
    }

    let spec_shadow = clamp(shadow_term * 2.0 + 0.3333, 0.0, 1.0);
    let R = reflect(-L, N);
    let rdotv = clamp(dot(R, V), 0.0, 1.0);
    let spec_power = gloss.a * spec_power_scale + 1.0;
    let spec_term = pow(rdotv, spec_power);
    let spec = eff_light * (spec_shadow * gloss.rgb) * spec_term;

    var lit = diffuse_srgb * eff_light + spec;

    // Local light rim (`Uber` uses fixed 1.5 multiplier).
    let ndotv = dot(N, V);
    let rim_gloss = clamp(dot(gloss.rgb, vec3<f32>(0.5)), 0.0, 1.0) * 0.6 + 0.15;
    let rim_up = clamp(1.1 - N.y * N.y, 0.0, 1.0);
    let rim_fresnel = clamp((0.5 - abs(ndotv)) * 2.5, 0.0, 1.0);
    let rim_factor = select(0.0, rim_fresnel * rim_gloss * rim_up, abs(ndotv) <= 1.0);
    lit = mix(lit, eff_light * 1.5, rim_factor);

    if apply_contrast_gamma {
        let gamma = 1.08 - 0.13 * (ndotl * shadow_term);
        lit = pow(max(lit, vec3<f32>(1e-5)), vec3<f32>(gamma));
    }

    return lit;
}

/// Evaluates all clustered point and spot lights using SWTOR's exact additive
/// local-light math and Bevy's shadow maps.
fn swtor_evaluate_local_lights(
    in: PbrInput,
    N: vec3<f32>,
    V: vec3<f32>,
    diffuse_srgb: vec3<f32>,
    gloss: vec4<f32>,
    view_z: f32,
    spec_power_scale: f32,
    apply_contrast_gamma: bool,
    ramp_tex: texture_2d<f32>,
    ramp_samp: sampler,
) -> vec3<f32> {
    let cluster_index = clustering::view_fragment_cluster_index(
        in.frag_coord.xy,
        view_z,
        in.is_orthographic,
    );
    let ranges = clustering::unpack_clusterable_object_index_ranges(cluster_index);
    var total = vec3<f32>(0.0);
    // How many lamps reach this pixel, each counting from 0 at the edge of
    // its range to 1 a little way in, for the fill-lamp cap below.
    var reach: f32 = 0.0;

    // Point lights.
    for (var i: u32 = ranges.first_point_light_index_offset;
            i < ranges.first_spot_light_index_offset;
            i = i + 1u) {
        let light_id = clustering::get_clusterable_object_id(i);
        let light = &view_bindings::clustered_lights.data[light_id];
        let to_light = (*light).position_radius.xyz - in.world_position.xyz;
        let dist_sq = dot(to_light, to_light);
        let inv_range_sq = (*light).color_inverse_square_range.w;
        let range_factor = clamp(1.0 - dist_sq * inv_range_sq, 0.0, 1.0);
        // SWTOR local lights use a smooth [0..1] falloff curve over [0..range]
        // (`lightFalloffMapSampler`) with no 1/(d^2 + 1) inverse-square decay.
        let atten = range_factor * range_factor;
        if atten < 0.0078125 {
            continue;
        }
        reach = reach + smoothstep(0.0, 0.1, atten);
        let L = to_light * inverseSqrt(max(dist_sq, 1e-6));
        var shadow: f32 = 1.0;
        if (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                && ((*light).flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
            shadow = shadows::fetch_point_shadow(light_id, in.world_position, in.world_normal, in.frag_coord.xy);
        }
        // Normalize Bevy candela (`lamp_lumens / 4pi`) back to SWTOR lamp intensity.
        let raw_col = (*light).color_inverse_square_range.rgb * 0.000014;
        let light_col = clamp(swtor_linear_to_srgb(raw_col), vec3<f32>(0.0), vec3<f32>(1.5));
        total = total + swtor_uber_local_light(
            N, V, L, atten, shadow, diffuse_srgb, gloss, light_col,
            spec_power_scale, apply_contrast_gamma, ramp_tex, ramp_samp,
        );
    }

    // Spot lights.
    for (var i: u32 = ranges.first_spot_light_index_offset;
            i < ranges.first_reflection_probe_index_offset;
            i = i + 1u) {
        let light_id = clustering::get_clusterable_object_id(i);
        let light = &view_bindings::clustered_lights.data[light_id];
        let to_light = (*light).position_radius.xyz - in.world_position.xyz;
        let dist_sq = dot(to_light, to_light);
        let inv_range_sq = (*light).color_inverse_square_range.w;
        let range_factor = clamp(1.0 - dist_sq * inv_range_sq, 0.0, 1.0);
        let dist_atten = range_factor * range_factor;
        if dist_atten < 0.0078125 {
            continue;
        }
        let L = to_light * inverseSqrt(max(dist_sq, 1e-6));

        // Reconstruct spot direction from Bevy's packed light_custom_data.xy.
        let dir_x = (*light).light_custom_data.x;
        let dir_z = (*light).light_custom_data.y;
        let dir_y_sq = max(1.0 - dir_x * dir_x - dir_z * dir_z, 0.0);
        var dir_y = sqrt(dir_y_sq);
        if ((*light).flags & mesh_view_types::POINT_LIGHT_FLAGS_SPOT_LIGHT_Y_NEGATIVE) != 0u {
            dir_y = -dir_y;
        }
        let spot_dir = vec3<f32>(dir_x, dir_y, dir_z);
        let cd = dot(-spot_dir, L);
        let cone_atten = clamp(cd * (*light).light_custom_data.z + (*light).light_custom_data.w, 0.0, 1.0);
        let atten = dist_atten * cone_atten * cone_atten;
        if atten < 0.0078125 {
            continue;
        }
        reach = reach + smoothstep(0.0, 0.1, atten);

        var shadow: f32 = 1.0;
        if (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                && ((*light).flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
            shadow = shadows::fetch_spot_shadow(
                light_id,
                in.world_position,
                in.world_normal,
                (*light).shadow_map_near_z,
                in.frag_coord.xy,
            );
        }
        let raw_col = (*light).color_inverse_square_range.rgb * 0.000014;
        let light_col = clamp(swtor_linear_to_srgb(raw_col), vec3<f32>(0.0), vec3<f32>(1.5));
        total = total + swtor_uber_local_light(
            N, V, L, atten, shadow, diffuse_srgb, gloss, light_col,
            spec_power_scale, apply_contrast_gamma, ramp_tex, ramp_samp,
        );
    }

    // A room whose placed fill lamps all reach the same floor (the Jedi
    // Temple's atrium holds nineteen, each meant as a soft fill) is not lit by
    // their plain sum: past six lamps on one pixel their share is scaled so
    // the sum stays that of six. [verify] against the game's own lamp cap.
    //
    // The count is the lamps that reach this pixel, not the lamps listed for
    // the pixel's light cluster, and not their summed falloff either: the
    // atrium's lamps each reach its floor at a third of their strength, so
    // their falloffs never add up to six and nothing was scaled. A
    // cluster's list holds every lamp whose range touches any part of the
    // cluster's screen tile, so it changes from tile to tile, and scaling by
    // it drew the tile grid as bright and dark squares on interior walls.
    return total * min(1.0, 6.0 / max(reach, 1.0));
}

/// Computes SWTOR's screen-space shadow dither offset in texels with default
/// offsets `(0, 0)` and dither multiplier `1.0`.
fn swtor_shadow_dither_xy(frag_coord_xy: vec2<f32>) -> vec2<f32> {
    let col = i32(floor(frag_coord_xy.x));
    let row = i32(floor(frag_coord_xy.y));
    let ix = (((3 * (row % 3) + 1 + col % 5) % 5) + 5) % 5;
    let iy = (((3 * (col % 3) + 1 + row % 7) % 7) + 7) % 7;

    var dx: f32 = 0.1;
    if ix == 0 {
        dx = -1.0;
    } else if ix == 1 {
        dx = 0.6;
    } else if ix == 2 {
        dx = -0.45;
    } else if ix == 3 {
        dx = 0.85;
    }

    var dy: f32 = -0.85;
    if iy == 0 {
        dy = 1.0;
    } else if iy == 1 {
        dy = 0.35;
    } else if iy == 2 {
        dy = -0.65;
    } else if iy == 3 {
        dy = -0.25;
    } else if iy == 4 {
        dy = 0.5;
    } else if iy == 5 {
        dy = 0.1;
    }

    return vec2<f32>(dx, dy) * 1.25;
}

/// Samples one directional shadow cascade with SWTOR's 7-tap screen-space
/// dithered PCF kernel (4 outer + 3 inner taps weighted by `1/7`), matching
/// character directional shadow filtering.
fn swtor_sample_cascade_pcf7(
    light_id: u32,
    cascade_index: u32,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    frag_coord_xy: vec2<f32>,
) -> f32 {
    let light = &view_bindings::lights.directional_lights[light_id];
    let cascade = &(*light).cascades[cascade_index];
    let texel_size = (*cascade).texel_size;

    let normal_offset = (*light).shadow_normal_bias * texel_size * world_normal;
    let depth_offset = (*light).shadow_depth_bias * (*light).direction_to_light;
    let offset_pos = vec4<f32>(world_position.xyz + normal_offset + depth_offset, world_position.w);

    let light_local = shadows::world_to_directional_light_local(light_id, cascade_index, offset_pos);
    if light_local.w == 0.0 {
        return 1.0;
    }

    let array_index = i32((*light).depth_texture_base_index + cascade_index);
    let dither = swtor_shadow_dither_xy(frag_coord_xy);

    let dims = vec2<f32>(textureDimensions(view_bindings::directional_shadow_textures));
    let uv_texel = 1.0 / max(dims, vec2<f32>(1.0));
    let base_uv = light_local.xy;
    let depth = light_local.z;
    let outer_center = base_uv + dither * uv_texel;
    let inner_center = base_uv + (dither * 0.666) * uv_texel;
    let r = uv_texel * 1.75;

    var sum: f32 = 0.0;
    sum = sum + shadow_sampling::sample_shadow_map_hardware(outer_center + vec2<f32>( 0.91, -1.03) * r, depth, array_index);
    sum = sum + shadow_sampling::sample_shadow_map_hardware(outer_center + vec2<f32>(-1.01, -0.95) * r, depth, array_index);
    sum = sum + shadow_sampling::sample_shadow_map_hardware(outer_center + vec2<f32>( 0.94,  0.98) * r, depth, array_index);
    sum = sum + shadow_sampling::sample_shadow_map_hardware(outer_center + vec2<f32>(-0.97,  0.92) * r, depth, array_index);
    sum = sum + shadow_sampling::sample_shadow_map_hardware(inner_center + vec2<f32>( 0.95, -0.25) * r, depth, array_index);
    sum = sum + shadow_sampling::sample_shadow_map_hardware(inner_center + vec2<f32>(-0.97,  0.20) * r, depth, array_index);
    sum = sum + shadow_sampling::sample_shadow_map_hardware(inner_center, depth, array_index);
    return sum * 0.14285714;
}

/// Fetches directional shadow visibility using SWTOR's 7-tap screen-space
/// dithered PCF, smooth cascade overlap blending, and outer 22% distance
/// fade-out over the farthest shadow cascade so distant shadows dissolve
/// gradually instead of cutting off along a hard edge.
fn swtor_fetch_directional_shadow(
    light_id: u32,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    view_z: f32,
    frag_coord_xy: vec2<f32>,
) -> f32 {
    let light = &view_bindings::lights.directional_lights[light_id];
    let n_cascades = (*light).num_cascades;
    if n_cascades == 0u {
        return 1.0;
    }
    let max_dist = (*light).cascades[n_cascades - 1u].far_bound;
    let depth = -view_z;
    if depth >= max_dist {
        return 1.0;
    }

    var shadow: f32 = 1.0;
    var c_idx: u32 = n_cascades;
    for (var i: u32 = 0u; i < n_cascades; i = i + 1u) {
        if depth < (*light).cascades[i].far_bound {
            c_idx = i;
            break;
        }
    }
    if c_idx < n_cascades {
        shadow = swtor_sample_cascade_pcf7(
            light_id, c_idx, world_position, world_normal, frag_coord_xy,
        );
        let next_idx = c_idx + 1u;
        if next_idx < n_cascades {
            let this_far = (*light).cascades[c_idx].far_bound;
            let next_near = (1.0 - (*light).cascades_overlap_proportion) * this_far;
            if depth >= next_near {
                let blend_t = clamp((depth - next_near) / max(this_far - next_near, 1e-4), 0.0, 1.0);
                let next_s = swtor_sample_cascade_pcf7(
                    light_id, next_idx, world_position, world_normal, frag_coord_xy,
                );
                shadow = mix(shadow, next_s, blend_t);
            }
        }
    }

    let fade_start = max_dist * 0.78;
    let fade_t = smoothstep(fade_start, max_dist, depth);
    return mix(shadow, 1.0, fade_t);
}

/// Picks the primary directional light index from Bevy's extracted directional
/// light array (which is in arbitrary ECS order), preferring the shadow-casting
/// sun/key light and falling back to the brightest directional light.
fn swtor_primary_dir_light_index(n_dir: u32) -> u32 {
    var best_idx: u32 = 0u;
    var best_score: f32 = -1.0;
    for (var i: u32 = 0u; i < n_dir; i = i + 1u) {
        let dl = &view_bindings::lights.directional_lights[i];
        let luma = dot((*dl).color.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        let casts_shadow = ((*dl).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
        let score = luma + select(0.0, 1e9, casts_shadow);
        if score > best_score {
            best_score = score;
            best_idx = i;
        }
    }
    return best_idx;
}

/// Applies SWTOR's exact two-color sky-elevation distance fog (`Uber#firstPass`).
/// Returns `vec4(fogged_srgb, fog_amt)` so callers can attenuate post-fog emissive
/// by `clamp(1.4 - fog_amt, 0.0, 1.0)`.
fn swtor_apply_fog(
    lit_srgb: vec3<f32>,
    world_pos: vec3<f32>,
    ramp_tex: texture_2d<f32>,
) -> vec4<f32> {
    let t6 = textureLoad(ramp_tex, vec2<i32>(6, 3), 0);
    if t6.y < 0.5 {
        return vec4<f32>(lit_srgb, 0.0);
    }
    let t2 = textureLoad(ramp_tex, vec2<i32>(2, 3), 0);
    let t3 = textureLoad(ramp_tex, vec2<i32>(3, 3), 0);
    let t4 = textureLoad(ramp_tex, vec2<i32>(4, 3), 0);
    let t5 = textureLoad(ramp_tex, vec2<i32>(5, 3), 0);

    let cam_pos = view_bindings::view.world_position;
    let delta = world_pos - cam_pos;
    let dist = length(delta);

    let fog_start = max(t5.x * 512.0, 1.0);
    let fog_ramp = max(t5.y * 1024.0, 1.0);
    let fog_min = t3.w;
    let fog_max = t4.w;
    let fog_span = max(fog_max - fog_min, 0.0);

    var fog_amt = clamp(dist / fog_start, 0.0, 1.0) * fog_min
        + clamp((dist - fog_start) / fog_ramp, 0.0, 1.0) * fog_span;

    let is_two_color = t2.w > 0.5;
    let colors_start = t5.z * 512.0;
    let colors_end = max(t5.w * 1024.0, colors_start + 1.0);
    let color_t = clamp((dist - colors_start) / (colors_end - colors_start), 0.0, 1.0);
    var fog_col = select(t2.rgb, mix(t2.rgb, t3.rgb, color_t), is_two_color);

    if is_two_color {
        let sky_boost = t6.x * 2.0;
        let sky_t = clamp(((world_pos.y - cam_pos.y) * 1.75) / max(dist, 0.001), 0.0, 1.0);
        fog_col = mix(fog_col, t4.rgb, sky_t);
        fog_amt = clamp(fog_amt * (1.0 + sky_t * sky_boost), 0.0, 1.0);
    }

    let clamped_amt = clamp(fog_amt, 0.0, 1.0);
    return vec4<f32>(mix(lit_srgb, fog_col, clamped_amt), clamped_amt);
}

/// Evaluates the full SWTOR `Uber` lighting model (primary directional light +
/// clustered local lights + two-color sky-elevation fog + black-floor lift +
/// post-fog HDR emissive) and returns linear RGB ready for post-processing.
fn apply_swtor_uber_lighting(
    in: PbrInput,
    ramp_tex: texture_2d<f32>,
    ramp_samp: sampler,
    spec_power_scale: f32,
    apply_contrast_gamma: bool,
) -> vec4<f32> {
    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z,
    ), in.world_position);
    let local_srgb = swtor_evaluate_local_lights(
        in, normalize(in.N), normalize(in.V),
        swtor_linear_to_srgb(in.material.base_color.rgb), swtor_extract_gloss(in), view_z,
        spec_power_scale, apply_contrast_gamma, ramp_tex, ramp_samp,
    );
    return apply_swtor_uber_lighting_with_lamps(
        in, ramp_tex, ramp_samp, spec_power_scale, apply_contrast_gamma, local_srgb,
    );
}

/// [`apply_swtor_uber_lighting`] with the local lamps' light, in sRGB, worked
/// out by the caller.
fn apply_swtor_uber_lighting_with_lamps(
    in: PbrInput,
    ramp_tex: texture_2d<f32>,
    ramp_samp: sampler,
    spec_power_scale: f32,
    apply_contrast_gamma: bool,
    local_srgb: vec3<f32>,
) -> vec4<f32> {
    let N = normalize(in.N);
    let V = normalize(in.V);
    let diffuse_srgb = swtor_linear_to_srgb(in.material.base_color.rgb);
    let gloss = swtor_extract_gloss(in);
    let room_params = swtor_read_room_params(ramp_tex);
    let rim_scale = select(1.0, room_params.x, room_params.w > 0.5);
    let sky_refl_scale = select(0.35, room_params.y, room_params.w > 0.5);

    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z,
    ), in.world_position);

    let ambient_srgb = swtor_linear_to_srgb(view_bindings::lights.ambient_color.rgb * 0.0012);
    let n_dir = view_bindings::lights.n_directional_lights;

    var lit_srgb = vec3<f32>(0.0);
    if n_dir > 0u {
        let key_idx = swtor_primary_dir_light_index(n_dir);
        let key = &view_bindings::lights.directional_lights[key_idx];
        let L = normalize((*key).direction_to_light);
        var shadow: f32 = 1.0;
        if (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                && ((*key).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
            shadow = swtor_fetch_directional_shadow(key_idx, in.world_position, in.world_normal, view_z, in.frag_coord.xy);
        }
        // Normalize Bevy directional illuminance into SWTOR diffuseLightColor (~0.5..1.5).
        let key_col = select(
            clamp(swtor_linear_to_srgb((*key).color.rgb * 0.00025), vec3<f32>(0.05), vec3<f32>(2.0)),
            swtor_read_diffuse_tint(ramp_tex) * max(room_params.z, 0.25),
            room_params.w > 0.5,
        );
        // Avoid double-counting Bevy's legacy multi-directional fill rig when
        // the room's SWTOR 2D ramp already encodes front, side, and back light.
        let eff_ambient = select(ambient_srgb, vec3<f32>(0.0), room_params.w > 0.5);
        lit_srgb = swtor_uber_directional(
            N, V, L, shadow, diffuse_srgb, gloss, key_col, eff_ambient,
            rim_scale, sky_refl_scale, spec_power_scale, apply_contrast_gamma,
            ramp_tex, ramp_samp,
        );
    } else {
        lit_srgb = diffuse_srgb * max(ambient_srgb, vec3<f32>(0.25));
    }

    // Additive local point and spot lights.
    lit_srgb = lit_srgb + local_srgb;

    // SWTOR two-color sky-elevation distance fog + `minReturnColor` floor.
    let fogged = swtor_apply_fog(lit_srgb, in.world_position.xyz, ramp_tex);
    let final_srgb = clamp(fogged.rgb + SWTOR_MIN_RETURN_COLOR, vec3<f32>(0.0), vec3<f32>(1.0));
    let emissive_atten = clamp(1.4 - fogged.w, 0.0, 1.0);
    let final_linear = swtor_srgb_to_linear(final_srgb) + in.material.emissive.rgb * emissive_atten;
    return vec4<f32>(final_linear, in.material.base_color.a);
}

/// Evaluates SWTOR's `Grass` and `Vegetation` lighting model.
///
/// Unlike `Uber`, foliage and grass shaders do not apply the `1.05` ramp
/// multiplier, `light_boost`, Phong specular, stylized rim light, or hemisphere
/// sky reflection. They multiply the 2D lighting ramp directly by
/// `diffuseLightColor`, add shadow-gated directional backlit translucency when
/// looking toward the primary light, and apply the dynamic per-pixel contrast
/// curve (`1.08 - 0.13 * (ndotl * shadow + backlit_luma)`).
fn apply_swtor_vegetation_lighting(
    in: PbrInput,
    ramp_tex: texture_2d<f32>,
    ramp_samp: sampler,
    translucency: f32,
) -> vec4<f32> {
    let N = normalize(in.N);
    let V = normalize(in.V);
    let diffuse_srgb = swtor_linear_to_srgb(in.material.base_color.rgb);
    let room_params = swtor_read_room_params(ramp_tex);

    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z,
    ), in.world_position);

    let ambient_srgb = swtor_linear_to_srgb(view_bindings::lights.ambient_color.rgb * 0.0012);
    let n_dir = view_bindings::lights.n_directional_lights;

    var lit_srgb = vec3<f32>(0.0);
    if n_dir > 0u {
        let key_idx = swtor_primary_dir_light_index(n_dir);
        let key = &view_bindings::lights.directional_lights[key_idx];
        let L = normalize((*key).direction_to_light);
        let ndotl = dot(N, L);
        let term = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
        var shadow: f32 = 1.0;
        if (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                && ((*key).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
            shadow = swtor_fetch_directional_shadow(key_idx, in.world_position, in.world_normal, view_z, in.frag_coord.xy);
        }
        let shadow_term = shadow * term;
        let key_col = select(
            clamp(swtor_linear_to_srgb((*key).color.rgb * 0.00025), vec3<f32>(0.05), vec3<f32>(2.0)),
            swtor_read_diffuse_tint(ramp_tex) * max(room_params.z, 0.25),
            room_params.w > 0.5,
        );
        let eff_ambient = select(ambient_srgb, vec3<f32>(0.0), room_params.w > 0.5);

        let ramp_col = swtor_sample_ramp(ramp_tex, ramp_samp, ndotl, shadow_term);
        let back_dot = pow(clamp(dot(-V, L), 0.0, 1.0), 6.0);
        let backlit = ramp_col * (shadow_term * back_dot * translucency);
        let base_light = ramp_col * key_col + backlit;

        lit_srgb = diffuse_srgb * base_light + diffuse_srgb * eff_ambient;
        let backlit_luma = dot(vec3<f32>(0.299, 0.587, 0.114), backlit);
        let gamma = 1.08 - 0.13 * (ndotl * shadow_term + backlit_luma);
        lit_srgb = pow(max(lit_srgb, vec3<f32>(1e-5)), vec3<f32>(gamma));
    } else {
        lit_srgb = diffuse_srgb * max(ambient_srgb, vec3<f32>(0.25));
    }

    // Additive local point and spot lights (diffuse only, no specular glare on foliage).
    lit_srgb = lit_srgb + swtor_evaluate_local_lights(
        in, N, V, diffuse_srgb, vec4<f32>(0.0), view_z,
        63.0, true, ramp_tex, ramp_samp,
    );

    // SWTOR two-color sky-elevation distance fog + `minReturnColor` floor.
    let fogged = swtor_apply_fog(lit_srgb, in.world_position.xyz, ramp_tex);
    let final_srgb = clamp(fogged.rgb + SWTOR_MIN_RETURN_COLOR, vec3<f32>(0.0), vec3<f32>(1.0));
    let emissive_atten = clamp(1.4 - fogged.w, 0.0, 1.0);
    let final_linear = swtor_srgb_to_linear(final_srgb) + in.material.emissive.rgb * emissive_atten;
    return vec4<f32>(final_linear, in.material.base_color.a);
}
