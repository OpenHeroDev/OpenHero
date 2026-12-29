// SWTOR 3-tier BloomBlurPass + BloomComposite + ColorCube 3D LUT + LMS Daltonization
// post-processing shader.
//
// Implements the 7-tap separable blur, Karis-averaged extract downsample, 4-tap
// 3-tier composite, and merged 3D colour-grading + colorblind compensation.

#import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput

struct BloomPassUniform {
    // x = texel_step.x, y = texel_step.y, z = unused, w = intensity
    step_and_intensity: vec4<f32>,
    // xyz = layer0/1/2 weights (defaults 0.4, 0.7, 1.0), w = unused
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

/// How much of a fully masked colour goes into the bloom. The game takes all of
/// it. OpenHero's smaller share is older than the correct masks. It is kept, so
/// that the brightest masked surfaces glow about as strongly as before.
/// Surfaces drawn by Bevy's own shader still write an alpha of 1, or their
/// opacity, instead of a mask, and a full share would show that more.
const MASKED_SHARE: f32 = 0.35;

/// Extracts the masked colour and the HDR effect energy into the 1/4-res tier-1
/// buffer. A Karis-averaged 4-tap downsample suppresses single-pixel shimmer.
///
/// The frame's alpha says how much each pixel blooms. The room's highlight
/// cut-off is already part of that mask, so brightness is not tested again here.
/// A second test would keep a glowing fixture of moderate brightness from
/// blooming at all.
@fragment
fn fs_extract(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let step = params.step_and_intensity.xy;

    let s0 = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-step.x, -step.y), 0.0);
    let s1 = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>( step.x, -step.y), 0.0);
    let s2 = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-step.x,  step.y), 0.0);
    let s3 = textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>( step.x,  step.y), 0.0);

    let c0 = max(s0.rgb, vec3<f32>(0.0));
    let c1 = max(s1.rgb, vec3<f32>(0.0));
    let c2 = max(s2.rgb, vec3<f32>(0.0));
    let c3 = max(s3.rgb, vec3<f32>(0.0));

    let w0 = 1.0 / (1.0 + luma_rec601(c0));
    let w1 = 1.0 / (1.0 + luma_rec601(c1));
    let w2 = 1.0 / (1.0 + luma_rec601(c2));
    let w3 = 1.0 / (1.0 + luma_rec601(c3));
    let inv_w = 1.0 / (w0 + w1 + w2 + w3);
    let avg = (c0 * w0 + c1 * w1 + c2 * w2 + c3 * w3) * inv_w;
    let bloom_mask = clamp((s0.a * w0 + s1.a * w1 + s2.a * w2 + s3.a * w3) * inv_w, 0.0, 1.0);

    // Energy above 1.0 (lightsabers, effects) blooms in full. Everything else
    // blooms by its mask, so a matte surface does not bloom however bright it is.
    let hdr_excess = max(avg - vec3<f32>(1.0), vec3<f32>(0.0));
    let ldr = min(avg, vec3<f32>(1.0));
    let masked_bloom = ldr * bloom_mask * MASKED_SHARE;

    return vec4<f32>(hdr_excess + masked_bloom, 1.0);
}

/// SWTOR `BloomBlurPass`: bilinear-paired 5-tap separable blur equivalent to the
/// original 7-tap kernel (`w0=0.285716`, `w1+w2=0.321428` at `±1.3333313`, `w3=0.035714` at `±3.0`).
@fragment
fn fs_blur(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let step = params.step_and_intensity.xy;
    var acc = textureSampleLevel(src_tex, linear_sampler, in.uv - step * 3.0,       0.0).rgb * 0.035714;
    acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv - step * 1.3333313, 0.0).rgb * 0.321428;
    acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv,                    0.0).rgb * 0.285716;
    acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv + step * 1.3333313, 0.0).rgb * 0.321428;
    acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv + step * 3.0,       0.0).rgb * 0.035714;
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

/// Merged 4-tap `BloomComposite` + 3D `ColorCube` LUT grading + LMS Daltonization.
@fragment
fn fs_composite(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let scene = textureSampleLevel(src_tex, linear_sampler, in.uv, 0.0);
    var rgb = scene.rgb;

    let intensity = params.step_and_intensity.w;
    if intensity > 0.001 {
        let t1 = textureSampleLevel(tier1_tex, linear_sampler, in.uv, 0.0).rgb;
        let t2 = textureSampleLevel(tier2_tex, linear_sampler, in.uv, 0.0).rgb;
        let t3 = textureSampleLevel(tier3_tex, linear_sampler, in.uv, 0.0).rgb;
        let bloom = t1 * (params.layer_weights.x * intensity)
            + t2 * (params.layer_weights.y * intensity)
            + t3 * (params.layer_weights.z * intensity);
        rgb = rgb + bloom;
    }

    let grade_strength = clamp(params.grade_params.y, 0.0, 1.0);
    let cb_mode = params.colorblind_mode;
    let cb_strength = clamp(params.grade_params.z, 0.0, 1.0);
    let gamma = params.grade_params.w;
    let gamma_active = gamma > 0.0 && abs(gamma - 1.0) > 0.001;

    // Single sRGB round-trip fusing 3D LUT grading, LMS Daltonization, gamma
    // lift, and 1-LSB Interleaved Gradient Noise dithering while preserving
    // HDR energy above 1.0.
    let over = max(rgb - vec3<f32>(1.0), vec3<f32>(0.0));
    let srgb = linear_to_srgb(rgb);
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
