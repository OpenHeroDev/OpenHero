// SWTOR 3-tier BloomBlurPass + BloomComposite + ColorCube 3D LUT + LMS Daltonization
// post-processing shader.
//
// Implements the Karis-averaged extract downsample, the game's 7-tap blur, its
// 12-tap spread of the coarsest tier, the composite of the three tiers, and the
// merged 3D colour-grading + colorblind compensation.

#import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput

struct BloomPassUniform {
    // x = texel_step.x, y = texel_step.y, z = hdr_share, w = intensity
    step_and_strength: vec4<f32>,
    // xyz = the weights of the three tiers, w = unused
    layer_weights: vec4<f32>,
    // x = blend, y = grade_strength, z = colorblind_strength, w = unused
    grade_params: vec4<f32>,
    // 0 = Off, 1 = Protanopia, 2 = Deuteranopia, 3 = Tritanopia
    colorblind_mode: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var<uniform> params: BloomPassUniform;

// Additional bindings used only by the final `fs_composite` pipeline layout.
@group(0) @binding(3) var tier1_tex: texture_2d<f32>;
@group(0) @binding(4) var tier2_tex: texture_2d<f32>;
@group(0) @binding(5) var tier3_tex: texture_2d<f32>;
@group(0) @binding(6) var lut_a: texture_3d<f32>;
@group(0) @binding(7) var lut_b: texture_3d<f32>;
@group(0) @binding(8) var lut_sampler: sampler;

fn luma_rec601(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.299, 0.587, 0.114));
}

/// Extracts what blooms into the 1/4-res tier-1 buffer, with a Karis-averaged
/// 4-tap downsample that suppresses single-pixel shimmer.
///
/// The alpha of the frame is each pixel's bloom amount. As in the game, the
/// colour times that amount blooms, and no brightness cut-off applies. Colour
/// above 1, which the game's frame cannot hold, blooms by `hdr_share` whatever
/// the alpha is. Only a camera with a floating-point target has such colour.
///
/// The tiers hold display values and not linear light, as the game's do.
@fragment
fn fs_extract(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let step = params.step_and_strength.xy;
    let hdr_share = params.step_and_strength.z;

    let s0 = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-step.x, -step.y), 0.0);
    let s1 = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>( step.x, -step.y), 0.0);
    let s2 = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-step.x,  step.y), 0.0);
    let s3 = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>( step.x,  step.y), 0.0);

    let c0 = display_unclamped(s0.rgb);
    let c1 = display_unclamped(s1.rgb);
    let c2 = display_unclamped(s2.rgb);
    let c3 = display_unclamped(s3.rgb);

    let w0 = 1.0 / (1.0 + luma_rec601(c0));
    let w1 = 1.0 / (1.0 + luma_rec601(c1));
    let w2 = 1.0 / (1.0 + luma_rec601(c2));
    let w3 = 1.0 / (1.0 + luma_rec601(c3));
    let inv_w = 1.0 / (w0 + w1 + w2 + w3);
    let avg = (c0 * w0 + c1 * w1 + c2 * w2 + c3 * w3) * inv_w;
    let hdr_excess = max(avg - vec3<f32>(1.0), vec3<f32>(0.0));

    // Each tap is weighed by its own bloom amount, so a glowing pixel does not
    // lend its amount to a bright neighbour that does not bloom.
    let one = vec3<f32>(1.0);
    let masked = (min(c0, one) * (clamp(s0.a, 0.0, 1.0) * w0)
        + min(c1, one) * (clamp(s1.a, 0.0, 1.0) * w1)
        + min(c2, one) * (clamp(s2.a, 0.0, 1.0) * w2)
        + min(c3, one) * (clamp(s3.a, 0.0, 1.0) * w3)) * inv_w;

    return vec4<f32>(hdr_excess * hdr_share + masked, 1.0);
}

/// Linear light as display values. Colour above 1 goes on along the same curve.
fn display_unclamped(c: vec3<f32>) -> vec3<f32> {
    let light = max(c, vec3<f32>(0.0));
    let lo = light * 12.92;
    let hi = 1.055 * pow(light, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, light <= vec3<f32>(0.0031308));
}

/// The game's 7-tap blur, which it runs once for each tier. The offsets are in
/// texels of the finer picture. `step` is the size of one such texel.
@fragment
fn fs_blur(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let step = params.step_and_strength.xy;
    var acc = textureSampleLevel(src_tex, linear_sampler, in.uv, 0.0).rgb * 0.3;
    acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv + step * vec2<f32>( 2.0,  0.0), 0.0).rgb * 0.15;
    acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv + step * vec2<f32>(-2.0,  0.0), 0.0).rgb * 0.15;
    acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv + step * vec2<f32>(-1.0, -2.0), 0.0).rgb * 0.1;
    acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv + step * vec2<f32>( 1.0, -2.0), 0.0).rgb * 0.1;
    acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv + step * vec2<f32>(-1.0,  2.0), 0.0).rgb * 0.1;
    acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv + step * vec2<f32>( 1.0,  2.0), 0.0).rgb * 0.1;
    return vec4<f32>(acc, 1.0);
}

/// The wide spread of the coarsest tier, which makes the long glow to the left
/// and right of bright things. The offsets are in texels of the middle tier,
/// and `step` is the size of one.
@fragment
fn fs_spread(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let step = params.step_and_strength.xy;
    var acc = vec3<f32>(0.0);
    for (var row = -1.0; row < 2.0; row = row + 2.0) {
        let y = row * 2.0;
        acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv + step * vec2<f32>(row * 12.0, 0.0), 0.0).rgb * 0.035714;
        acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv + step * vec2<f32>(-8.0, y), 0.0).rgb * 0.035714;
        acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv + step * vec2<f32>(-4.0, y), 0.0).rgb * 0.107142;
        acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv + step * vec2<f32>( 0.0, y), 0.0).rgb * 0.178574;
        acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv + step * vec2<f32>( 4.0, y), 0.0).rgb * 0.107142;
        acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv + step * vec2<f32>( 8.0, y), 0.0).rgb * 0.035714;
    }
    return vec4<f32>(acc, 1.0);
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let lo = clamped * 12.92;
    let hi = 1.055 * pow(clamped, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, clamped <= vec3<f32>(0.0031308));
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let lo = clamped / 12.92;
    let hi = pow((clamped + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, clamped <= vec3<f32>(0.04045));
}

fn sample_lut(lut: texture_3d<f32>, srgb: vec3<f32>) -> vec3<f32> {
    let dims = vec3<f32>(textureDimensions(lut));
    let scale = (dims - vec3<f32>(1.0)) / dims;
    let offset = vec3<f32>(0.5) / dims;
    return textureSampleLevel(lut, lut_sampler, srgb * scale + offset, 0.0).rgb;
}

fn apply_colorblind(rgb: vec3<f32>, mode: u32, strength: f32) -> vec3<f32> {
    if mode == 0u || strength <= 0.001 {
        return rgb;
    }
    // LMS Daltonization compensation for Protanopia (1), Deuteranopia (2), and Tritanopia (3).
    let l = 17.8824 * rgb.r + 43.5161 * rgb.g + 4.11935 * rgb.b;
    let m = 3.45565 * rgb.r + 27.1554 * rgb.g + 3.86714 * rgb.b;
    let s = 0.0299566 * rgb.r + 0.184309 * rgb.g + 1.46709 * rgb.b;
    var sim_l = l;
    var sim_m = m;
    var sim_s = s;
    if mode == 1u {
        sim_l = 2.02344 * m - 2.52581 * s;
    } else if mode == 2u {
        sim_m = 0.494207 * l + 1.24827 * s;
    } else {
        sim_s = -0.395913 * l + 0.801109 * m;
    }
    let sim_r = 0.0809444479 * sim_l - 0.130504409 * sim_m + 0.116721066 * sim_s;
    let sim_g = -0.0102485335 * sim_l + 0.0540193266 * sim_m - 0.113614708 * sim_s;
    let sim_b = -0.000365296938 * sim_l - 0.00412161469 * sim_m + 0.693511405 * sim_s;
    let err = rgb - vec3<f32>(sim_r, sim_g, sim_b);
    let comp = vec3<f32>(
        0.0,
        err.r * 0.7 + err.g,
        err.r * 0.7 + err.b,
    );
    let corrected = clamp(rgb + comp, vec3<f32>(0.0), vec3<f32>(1.0));
    return mix(rgb, corrected, clamp(strength, 0.0, 1.0));
}

/// Merged `BloomComposite` + 3D `ColorCube` LUT grading + LMS Daltonization.
@fragment
fn fs_composite(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let scene = textureSampleLevel(src_tex, linear_sampler, in.uv, 0.0);
    var rgb = scene.rgb;
    let over = max(rgb - vec3<f32>(1.0), vec3<f32>(0.0));
    var srgb = linear_to_srgb(rgb);

    // The game adds the bloom to display values. In linear light the same bloom
    // would lift dark surfaces several times as much as bright ones.
    let intensity = params.step_and_strength.w;
    if intensity > 0.001 {
        // The finest tier is averaged over four taps, half a texel to each side.
        let half_texel = params.step_and_strength.xy * 0.5;
        let t1 = (textureSampleLevel(tier1_tex, linear_sampler, in.uv - half_texel, 0.0).rgb
            + textureSampleLevel(tier1_tex, linear_sampler, in.uv + half_texel, 0.0).rgb
            + textureSampleLevel(tier1_tex, linear_sampler, in.uv + half_texel * vec2<f32>(1.0, -1.0), 0.0).rgb
            + textureSampleLevel(tier1_tex, linear_sampler, in.uv + half_texel * vec2<f32>(-1.0, 1.0), 0.0).rgb) * 0.25;
        let t2 = textureSampleLevel(tier2_tex, linear_sampler, in.uv, 0.0).rgb;
        let t3 = textureSampleLevel(tier3_tex, linear_sampler, in.uv, 0.0).rgb;
        let bloom = t1 * (params.layer_weights.x * intensity)
            + t2 * (params.layer_weights.y * intensity)
            + t3 * (params.layer_weights.z * intensity);
        srgb = min(srgb + bloom, vec3<f32>(1.0));
    }

    let grade_strength = clamp(params.grade_params.y, 0.0, 1.0);
    let cb_mode = params.colorblind_mode;
    let cb_strength = clamp(params.grade_params.z, 0.0, 1.0);
    let gamma = params.grade_params.w;
    let gamma_active = gamma > 0.0 && abs(gamma - 1.0) > 0.001;

    // Single sRGB round-trip fusing 3D LUT grading, LMS Daltonization, gamma
    // lift, and 1-LSB Interleaved Gradient Noise dithering while preserving
    // HDR energy above 1.0.
    var out_srgb = srgb;
    if grade_strength > 0.001 {
        let blend = clamp(params.grade_params.x, 0.0, 1.0);
        var graded: vec3<f32>;
        if blend <= 0.001 {
            graded = sample_lut(lut_a, srgb);
        } else if blend >= 0.999 {
            graded = sample_lut(lut_b, srgb);
        } else {
            let graded_a = sample_lut(lut_a, srgb);
            let graded_b = sample_lut(lut_b, srgb);
            graded = mix(graded_a, graded_b, blend);
        }
        out_srgb = mix(srgb, graded, grade_strength);
    }
    if cb_mode != 0u && cb_strength > 0.001 {
        out_srgb = apply_colorblind(out_srgb, cb_mode, cb_strength);
    }
    if gamma_active {
        out_srgb = pow(out_srgb, vec3<f32>(1.0 / gamma));
    }
    let ign = fract(52.9829189 * fract(dot(in.position.xy, vec2<f32>(0.06711056, 0.00583715))));
    out_srgb = clamp(out_srgb + vec3<f32>((ign - 0.5) / 255.0), vec3<f32>(0.0), vec3<f32>(1.0));
    rgb = srgb_to_linear(out_srgb) + over;

    return vec4<f32>(rgb, scene.a);
}
