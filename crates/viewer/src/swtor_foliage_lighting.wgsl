// The lighting of trees, bushes and terrain grass, as the game's `Vegetation`,
// `VegetationHighQuality` and `Grass` shaders work it out.
//
// The shared parts (the ramp, the room light, the shadow and the fog) come from
// `swtor_lighting.wgsl`. The general formulas are in
// `docs/SHADER-LIGHTING-MATH-SPEC.md`.
//
// None of the three shaders has the `1.05` ramp multiplier, the light boost,
// the rim light or the sky reflection of `Uber`. Each adds light that shines
// through a leaf or a blade when the camera looks toward the sun.

#define_import_path viewer::swtor_foliage_lighting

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
    swtor_add_glow,
    swtor_bloom_alpha,
    swtor_emissive_bloom_strength,
    swtor_emissive_mask,
    swtor_eval_fog,
    swtor_fetch_directional_shadow_single,
    swtor_fetch_directional_shadow_tiered,
    swtor_get_sun_mask,
    swtor_linear_to_srgb,
    swtor_primary_dir_light_index,
    swtor_read_diffuse_tint,
    swtor_read_room_params,
    swtor_resolve_world_room_light,
    swtor_sample_ramp,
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

/// How far the ramp's coordinate moves for each step of the light's angle.
/// `swtor_sample_ramp` multiplies the angle it is given by this number.
const RAMP_SPAN: f32 = 0.484375;
/// The weights of red, green and blue in a colour's brightness.
const LUMA: vec3<f32> = vec3<f32>(0.299, 0.587, 0.114);
/// One game unit is 10 m.
const GAME_UNITS_PER_METRE: f32 = 0.1;

/// What the lighting reads of a plant's surface.
struct SwtorLeaf {
    /// Whether the material is `VegetationHighQuality` and not `Vegetation`.
    high_quality: bool,
    /// The normal with the normal map applied. Only high quality reads it.
    normal: vec3<f32>,
    /// The model's normal, as it is interpolated between the vertices. The game
    /// does not turn it around on the back of a leaf.
    vertex_normal: vec3<f32>,
    /// The view direction the high quality highlight is measured against.
    highlight_view: vec3<f32>,
    /// The gloss map: the highlight's colour, and its sharpness in alpha.
    gloss: vec4<f32>,
    /// The vertex's red colour byte, from 0 to 1. It says how much light
    /// shines through the leaf.
    red: f32,
    /// `vegetationParams1`.
    first_params: vec4<f32>,
    /// `vegetationParams2`.
    second_params: vec4<f32>,
}

/// `x` to the power of 10.
fn tenth_power(x: f32) -> f32 {
    let x2 = x * x;
    let x4 = x2 * x2;
    return x4 * x4 * x2;
}

/// The light of the `Vegetation` and `VegetationHighQuality` shaders, with the
/// lamps' light, the fog and the surface prepared by the caller.
///
/// With `s` as how much sun reaches the pixel, `R` as the ramp's colour and `B`
/// as the backlight, the light through the leaf is
/// `T = diffuse * (R + 0.2) * saturate(s + 0.4) * B`, and the pixel is
/// `diffuse * light colour * (R + T)`. The leaf's colour therefore counts
/// twice in `T`.
fn swtor_vegetation_lighting(
    in: PbrInput,
    ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
    leaf: SwtorLeaf,
    lamps_srgb: vec3<f32>,
    fog: SwtorPreparedFog,
    diffuse_srgb: vec3<f32>,
    view_z: f32,
) -> vec4<f32> {
    let t6 = fog.t6_row;
    let ambient_srgb = swtor_linear_to_srgb(view_bindings::lights.ambient_color.rgb * 0.0012);
    let n_dir = view_bindings::lights.n_directional_lights;

    var lit_srgb = vec3<f32>(0.0);
    let glow_mask = swtor_emissive_mask(in.material.emissive.rgb, diffuse_srgb);
    // Only a high quality leaf blooms.
    var bloom = 0.0;
    if !fog.fully_fogged {
        if n_dir > 0u {
            let room_params = swtor_read_room_params(ramp_tex);
            let key_idx = swtor_primary_dir_light_index(n_dir);
            let key = &view_bindings::lights.directional_lights[key_idx];
            let casts_shadows =
                ((*key).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
            let room_light = swtor_resolve_world_room_light(
                ramp_tex, t6.w, normalize((*key).direction_to_light), casts_shadows,
            );
            let L = room_light.xyz;
            let samples_shadows = room_light.w > 0.5;
            let mask = swtor_get_sun_mask();
            // Where the clouds hide the sun the shadow map changes nothing.
            let reads_map = mask > 0.0 && (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u;
            // Plants take no contact shadow, as in the game. Leaves are in the
            // depth prepass, so a contact shadow would let the cards of one
            // tree darken each other.

            // The light's angle as the ramp and as the contrast curve read it,
            // how much sun reaches the leaf, and the backlight before the
            // vertex and the material weigh it.
            var ramp_angle: f32;
            var contrast_angle: f32;
            var visible: f32;
            var back: f32;
            if leaf.high_quality {
                let ndotl = dot(leaf.normal, L);
                ramp_angle = ndotl;
                contrast_angle = ndotl;
                let sun = clamp((ndotl + 0.1) * 6.0, 0.0, 1.0);
                visible = sun;
                if samples_shadows {
                    visible = 0.0;
                    if ndotl > -0.1 && dot(leaf.vertex_normal, L) > -0.4 {
                        var shadow = 1.0;
                        if reads_map {
                            let quality_tier = select(1u, select(0u, 2u, t6.z > 0.75), t6.z > 0.1);
                            shadow = swtor_fetch_directional_shadow_tiered(
                                key_idx, in.world_position, in.world_normal, view_z,
                                in.frag_coord.xy, quality_tier,
                            );
                        }
                        // The game weighs the shadow by the sun's angle twice.
                        visible = sun * clamp(sun * shadow, 0.0, 1.0);
                    }
                }
                // The game leaves the way to the camera at its full length in
                // game units here. A leaf more than 10 m away therefore glows
                // over nearly the whole half of the view that faces the sun.
                let to_leaf = (in.world_position.xyz - view_bindings::view.world_position)
                    * GAME_UNITS_PER_METRE;
                back = tenth_power(clamp(dot(to_leaf, L), 0.0, 1.0));
            } else {
                // How far the ramp's coordinate lies past its middle. A strong
                // backlight softens the shading, and red darkens the inside of
                // the plant as far as the first parameter says.
                let softened = 1.0 - 0.5 * clamp(leaf.second_params.z - 1.0, 0.0, 1.0);
                let past_middle =
                    ((RAMP_SPAN * dot(leaf.vertex_normal, L) - 0.5) * softened + 0.5)
                    * mix(1.0, leaf.red, leaf.first_params.x);
                ramp_angle = past_middle / RAMP_SPAN;
                contrast_angle = 2.0 * past_middle;
                visible = 1.0;
                if samples_shadows {
                    // The side turned away from the sun gets none of it.
                    visible = 0.0;
                    if past_middle > 0.0 {
                        visible = 1.0;
                        if reads_map {
                            visible = swtor_fetch_directional_shadow_single(
                                key_idx, in.world_position, in.world_normal, view_z,
                            );
                        }
                    }
                }
                back = tenth_power(clamp(dot(-normalize(in.V), L), 0.0, 1.0));
            }
            let sunlit = visible * mask;
            let backlight = back * leaf.red * leaf.second_params.z;

            var key_col: vec3<f32>;
            var room_ambient = vec3<f32>(0.0);
            if room_params.w > 0.5 {
                key_col = swtor_read_diffuse_tint(ramp_tex) * max(room_params.z, 0.25);
            } else {
                // A room without a lighting ramp of its own.
                key_col = clamp(
                    swtor_linear_to_srgb((*key).color.rgb * 0.00025),
                    vec3<f32>(0.05), vec3<f32>(2.0),
                );
                room_ambient = ambient_srgb;
            }

            let ramp_col = swtor_sample_ramp(ramp_tex, ramp_samp, ramp_angle, sunlit);
            let through = diffuse_srgb * (ramp_col + vec3<f32>(0.2))
                * (clamp(sunlit + 0.4, 0.0, 1.0) * backlight);
            let light = (ramp_col + through) * key_col;
            lit_srgb = diffuse_srgb * (light + room_ambient);

            if leaf.high_quality {
                let towards = reflect(-L, leaf.normal);
                let spec_pow = pow(
                    clamp(dot(towards, leaf.highlight_view), 0.0, 1.0),
                    leaf.gloss.a * 64.0 + 1.0,
                );
                let light_gloss = leaf.gloss.rgb * light;
                let spec_visible = sunlit * spec_pow;
                lit_srgb = lit_srgb
                    + light_gloss * (spec_pow * clamp(sunlit * 2.0 + 0.3333, 0.0, 1.0));
                bloom = swtor_bloom_alpha(light_gloss, spec_visible);
            }

            let gamma = 1.08 - 0.13 * (sunlit * contrast_angle + dot(LUMA, through));
            lit_srgb = pow(max(lit_srgb, vec3<f32>(1e-5)), vec3<f32>(gamma));
        } else {
            lit_srgb = diffuse_srgb * max(ambient_srgb, vec3<f32>(0.25));
        }

        // The local lamps' light, worked out by the caller. A glowing part shows
        // its glow instead of the light that falls on it.
        lit_srgb = (lit_srgb + lamps_srgb) * (1.0 - glow_mask);
    }

    // The fog, and then the least colour the game ever shows.
    var fogged = vec4<f32>(lit_srgb, 0.0);
    if t6.y >= 0.5 {
        var fog_val = fog.fog_val;
        if !fog.fog_cached {
            fog_val = swtor_eval_fog(in.world_position.xyz, fog.t2_row, fog.t3_row, fog.t4_row, fog.t5_row, t6);
        }
        fogged = vec4<f32>(mix(lit_srgb, fog_val.rgb, fog_val.w), fog_val.w);
    }
    let final_srgb = clamp(fogged.rgb + SWTOR_MIN_RETURN_COLOR, vec3<f32>(0.0), vec3<f32>(1.0));
    let emissive_atten = clamp(1.4 - fogged.w, 0.0, 1.0);
    let final_linear = swtor_add_glow(final_srgb, in.material.emissive.rgb, emissive_atten);
    if leaf.high_quality {
        bloom = bloom + swtor_emissive_bloom_strength() * glow_mask;
    }
    return vec4<f32>(
        final_linear, swtor_world_alpha(in.material.flags, in.material.base_color.a, bloom),
    );
}

/// The light on a blade of terrain grass in display space, before the fog. It
/// reads the shadow map once and takes no lamps.
///
/// `ground` is the ground's normal, and it is not made one unit long again,
/// because the game does not do so either. `texel_srgb` is the sprite's colour
/// and `tint` the blade's own. `sheet_v` is the pixel's height in the whole
/// sprite sheet, counted from the top. `strength` is the material's
/// `vegetationParams2.z`. `sun` is how much of the primary light the scrolling
/// clouds let through.
fn swtor_grass_lighting(
    world_position: vec3<f32>,
    ground: vec3<f32>,
    view_z: f32,
    texel_srgb: vec3<f32>,
    tint: vec3<f32>,
    sheet_v: f32,
    strength: f32,
    sun: f32,
    ramp_tex: SwtorTexture,
    ramp_samp: SwtorSampler,
) -> vec3<f32> {
    let diffuse_srgb = texel_srgb * tint;
    let ambient_srgb = swtor_linear_to_srgb(view_bindings::lights.ambient_color.rgb * 0.0012);
    let n_dir = view_bindings::lights.n_directional_lights;
    if n_dir == 0u {
        return diffuse_srgb * max(ambient_srgb, vec3<f32>(0.25));
    }
    let room_params = swtor_read_room_params(ramp_tex);
    let key_idx = swtor_primary_dir_light_index(n_dir);
    let key = &view_bindings::lights.directional_lights[key_idx];
    let casts_shadows =
        ((*key).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u;
    let room_light = swtor_resolve_world_room_light(
        ramp_tex,
        tex_load(ramp_tex, vec2<i32>(6, 3)).w,
        normalize((*key).direction_to_light),
        casts_shadows,
    );
    let L = room_light.xyz;
    let ndotl = dot(ground, L);
    var sunlit = sun;
    if room_light.w > 0.5 {
        if ndotl <= 0.0 {
            // Ground turned away from the sun gets none of it.
            sunlit = 0.0;
        } else if sun > 0.0 {
            sunlit = sun * swtor_fetch_directional_shadow_single(
                key_idx, vec4<f32>(world_position, 1.0), ground, view_z,
            );
        }
    }

    var key_col: vec3<f32>;
    var room_ambient = vec3<f32>(0.0);
    if room_params.w > 0.5 {
        key_col = swtor_read_diffuse_tint(ramp_tex) * max(room_params.z, 0.25);
    } else {
        // A room without a lighting ramp of its own.
        key_col = clamp(
            swtor_linear_to_srgb((*key).color.rgb * 0.00025), vec3<f32>(0.05), vec3<f32>(2.0),
        );
        room_ambient = ambient_srgb;
    }

    // Grass reads the ramp at `0.5 * ndotl + 0.5`.
    let ramp_col = swtor_sample_ramp(ramp_tex, ramp_samp, ndotl * (0.5 / RAMP_SPAN), sunlit);
    // The light through the blade is strongest at the top of the sheet. It
    // does not take the light's colour, and the blade's tint counts twice.
    let V = normalize(view_bindings::view.world_position - world_position);
    let back = (1.0 - sheet_v) * clamp(dot(-V, L), 0.0, 1.0);
    let through = tint * ramp_col * (back * sunlit * strength);
    let lit_srgb = diffuse_srgb * (ramp_col * key_col + through + room_ambient);
    let gamma = 1.08 - 0.13 * (sunlit * ndotl + dot(LUMA, through));
    return pow(max(lit_srgb, vec3<f32>(1e-5)), vec3<f32>(gamma));
}
