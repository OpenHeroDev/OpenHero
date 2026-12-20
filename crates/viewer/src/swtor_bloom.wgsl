// SWTOR 3-tier BloomBlurPass + BloomComposite + ColorCube 3D LUT + LMS Daltonization
// post-processing shader.
//
// Implements the 7-tap separable blur, Karis-averaged extract downsample, 4-tap
// 3-tier composite, and merged 3D colour-grading + colorblind compensation.

#import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput

struct BloomPassUniform {
    // x = texel_step.x, y = texel_step.y, z = cutoff, w = intensity
    step_and_cutoff: vec4<f32>,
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

/// Extracts bright specular and HDR emissive energy into the 1/4-res tier-1 buffer
/// using a Karis-averaged 4-tap downsample to suppress single-pixel firefly shimmer.
@fragment
fn fs_extract(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let step = params.step_and_cutoff.xy;
    let cutoff = params.step_and_cutoff.z;

    let c0 = max(textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-step.x, -step.y), 0.0).rgb, vec3<f32>(0.0));
    let c1 = max(textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>( step.x, -step.y), 0.0).rgb, vec3<f32>(0.0));
    let c2 = max(textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>(-step.x,  step.y), 0.0).rgb, vec3<f32>(0.0));
    let c3 = max(textureSampleLevel(src_tex, linear_sampler, in.uv + vec2<f32>( step.x,  step.y), 0.0).rgb, vec3<f32>(0.0));

    let w0 = 1.0 / (1.0 + luma_rec601(c0));
    let w1 = 1.0 / (1.0 + luma_rec601(c1));
    let w2 = 1.0 / (1.0 + luma_rec601(c2));
    let w3 = 1.0 / (1.0 + luma_rec601(c3));
    let avg = (c0 * w0 + c1 * w1 + c2 * w2 + c3 * w3) / (w0 + w1 + w2 + w3);

    // Preserve full HDR emissive energy above 1.0 (lightsabers, consoles, VFX)
    // and softly extract specular/sky highlights above `cutoff`.
    let hdr_excess = max(avg - vec3<f32>(1.0), vec3<f32>(0.0));
    let ldr = min(avg, vec3<f32>(1.0));
    let luma = luma_rec601(ldr);
    let soft = smoothstep(cutoff, cutoff + 0.35, luma);
    let spec_bloom = ldr * soft * 0.35;

    return vec4<f32>(hdr_excess + spec_bloom, 1.0);
}

/// SWTOR `BloomBlurPass`: 7-tap separable weighted blur along `step_and_cutoff.xy`.
@fragment
fn fs_blur(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let step = params.step_and_cutoff.xy;
    var acc = textureSampleLevel(src_tex, linear_sampler, in.uv - step * 3.0, 0.0).rgb * 0.035714;
    acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv - step * 2.0, 0.0).rgb * 0.107142;
    acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv - step * 1.0, 0.0).rgb * 0.214286;
    acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv,              0.0).rgb * 0.285716;
    acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv + step * 1.0, 0.0).rgb * 0.214286;
    acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv + step * 2.0, 0.0).rgb * 0.107142;
    acc = acc + textureSampleLevel(src_tex, linear_sampler, in.uv + step * 3.0, 0.0).rgb * 0.035714;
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

    let intensity = params.step_and_cutoff.w;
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
    if grade_strength > 0.001 || (cb_mode != 0u && cb_strength > 0.001) {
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
        let final_srgb = apply_colorblind(out_srgb, cb_mode, cb_strength);
        rgb = srgb_to_linear(final_srgb);
    }

    // The Graphics page's gamma: 1.0 leaves the picture as it is, a higher
    // value lifts the mid-tones.
    let gamma = params.grade_params.w;
    if gamma > 0.0 && abs(gamma - 1.0) > 0.001 {
        // Light above 1.0 passes through unchanged, so gamma never clips it.
        let over = max(rgb - vec3<f32>(1.0), vec3<f32>(0.0));
        let srgb = linear_to_srgb(rgb);
        rgb = srgb_to_linear(pow(srgb, vec3<f32>(1.0 / gamma))) + over;
    }

    return vec4<f32>(rgb, scene.a);
}
