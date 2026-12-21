// Screen-space `ForceGhost` separable Gaussian blur and alpha-blended
// post-composite shader.
//
// Pass 1 (`fs_blur_h`): 1D horizontal Gaussian blur driven by `gaussian_sigma`
// and `sample_count`.
// Pass 2 (`fs_blur_v`): 1D vertical Gaussian blur driven by `gaussian_sigma`
// and `sample_count`.
// Pass 3 (`fs_composite`): Alpha-blended composite reading unblurred actor
// `src_tex` (`glossMap.a` in `.a`) and blurred `blur_tex`:
//   alpha = min(transparency, mask)
//   tint  = select(overlay.rgb, hue.rgb, overlay.a > 0.0)
//   rgb   = (blend_control * tint + blurred.rgb * blur_scale) * hue.w

#import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput

struct ForceGhostBlurUniform {
    /// `.xy` = texel step direction `(1/w, 0)` or `(0, 1/h)`, `.z` = `pair_count` (`1..=8`), `.w` = center weight `w0`.
    step_and_center: vec4<f32>,
    /// Precomputed bilinear-paired Gaussian `(weight, offset)` pairs, two per `vec4`
    /// (`x = w_a, y = off_a, z = w_b, w = off_b`).
    weights: array<vec4<f32>, 4>,
}

struct ForceGhostCompositeUniform {
    /// Spectral hue RGB in `.xyz`, glow multiplier in `.w`.
    hue: vec4<f32>,
    /// `.x` = `blend_control`, `.y` = `transparency`, `.z` = `1.0 / width`, `.w` = `1.0 / height`.
    controls: vec4<f32>,
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var<uniform> blur_params: ForceGhostBlurUniform;
@group(0) @binding(3) var blur_tex: texture_2d<f32>;
@group(0) @binding(4) var<uniform> comp_params: ForceGhostCompositeUniform;

fn eval_separable_gaussian(uv: vec2<f32>) -> vec4<f32> {
    let step_uv = blur_params.step_and_center.xy;
    let pair_count = i32(clamp(blur_params.step_and_center.z, 1.0, 8.0));
    var acc = textureSample(src_tex, linear_sampler, uv) * blur_params.step_and_center.w;

    for (var p: i32 = 0; p < 8; p = p + 1) {
        if p >= pair_count {
            break;
        }
        let packed = blur_params.weights[p / 2];
        let w = select(packed.x, packed.z, (p & 1) != 0);
        let tap_off = select(packed.y, packed.w, (p & 1) != 0);
        let off = step_uv * tap_off;
        acc = acc + (
            textureSample(src_tex, linear_sampler, clamp(uv + off, vec2<f32>(0.0), vec2<f32>(1.0)))
            + textureSample(src_tex, linear_sampler, clamp(uv - off, vec2<f32>(0.0), vec2<f32>(1.0)))
        ) * w;
    }

    return acc;
}

@fragment
fn fs_blur_h(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    return eval_separable_gaussian(in.uv);
}

@fragment
fn fs_blur_v(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    return eval_separable_gaussian(in.uv);
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let clamped = max(c, vec3<f32>(0.0));
    let lo = clamped / 12.92;
    let hi = pow((clamped + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, clamped <= vec3<f32>(0.04045));
}

@fragment
fn fs_composite(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let sharp = textureSample(src_tex, linear_sampler, in.uv);
    let blurred = textureSample(blur_tex, linear_sampler, in.uv);

    let mask_a = max(sharp.a, blurred.a * 0.65);
    if mask_a < 0.001 {
        discard;
    }

    // Subtle silhouette edge detection from unblurred alpha neighbors.
    let dx = comp_params.controls.z * 1.5;
    let l_a = textureSample(src_tex, linear_sampler, vec2<f32>(clamp(in.uv.x - dx, 0.0, 1.0), in.uv.y)).a;
    let r_a = textureSample(src_tex, linear_sampler, vec2<f32>(clamp(in.uv.x + dx, 0.0, 1.0), in.uv.y)).a;
    let edge = abs(select(0.0, 1.0, l_a <= 0.001) + select(0.0, 1.0, r_a <= 0.001) - 1.0) < 0.001;
    let edge_boost = select(1.0, 1.35, edge);

    // Match `ForceGhost__firstPass`: tint actor pixels with `hue.rgb`, add blurred halo,
    // and cap opacity by `min(transparency, mask_a)`.
    let tinted = select(
        sharp.rgb,
        comp_params.hue.rgb * (0.45 + 0.55 * dot(sharp.rgb, vec3<f32>(0.3333))),
        sharp.a > 0.001,
    );
    let rgb = (comp_params.controls.x * tinted + blurred.rgb * 0.65) * edge_boost * comp_params.hue.w;
    let alpha = min(comp_params.controls.y, mask_a);

    return vec4<f32>(srgb_to_linear(rgb), clamp(alpha, 0.0, 1.0));
}
