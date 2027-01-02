// The game's screen-space ambient occlusion. `occlusion` compares the depth
// around each pixel at half size, `blur_x` and `blur_y` smooth the result,
// and `resolve` stretches it over the part of the screen the main pass draws.

#import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput
#import bevy_render::view::View

@group(0) @binding(0) var scene_depth: texture_depth_2d;
@group(0) @binding(1) var<uniform> view: View;
@group(0) @binding(2) var source: texture_2d<f32>;
@group(0) @binding(3) var source_sampler: sampler;

/// The view distance in metres that the depth value 1 stands for.
const DEPTH_RANGE: f32 = 200.0;

/// The depth at a place in the view, 0 at the camera and 1 at 200 metres and
/// beyond. The sky is 1.
fn depth_at(uv: vec2<f32>) -> f32 {
    let origin = view.main_pass_viewport.xy;
    let size = view.main_pass_viewport.zw;
    let pixel = clamp(floor(uv * size), vec2<f32>(0.0), size - 1.0);
    let raw = textureLoad(scene_depth, vec2<i32>(origin + pixel), 0);
    // The depth buffer holds `near / distance`, so an empty pixel holds 0.
    return clamp(view.clip_from_view[3][2] / max(raw, 1e-9) / DEPTH_RANGE, 0.0, 1.0);
}

/// Two taps on opposite sides of the pixel. A tap that lies too far in front
/// of the pixel says nothing about it, so the opposite tap stands in for it.
/// The result is the sum of both.
fn tap_pair(uv: vec2<f32>, offset: vec2<f32>, d: f32, reach: f32) -> f32 {
    let diff = vec2<f32>(depth_at(uv + offset), depth_at(uv - offset)) - d;
    let open = clamp(diff * 2000.0 + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
    let near = clamp((diff + reach) / reach, vec2<f32>(0.0), vec2<f32>(1.0));
    let mirrored = mix(vec2<f32>(0.5), 1.0 - open, near);
    let both = mix(mirrored.yx, open, near);
    return both.x + both.y;
}

@fragment
fn occlusion(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    // This picture has half the size of the depth picture, so a pixel of it lies
    // on the corner of four depth pixels. It takes the middle of one of them.
    // Otherwise rounding picks the depth pixels, the two taps of a pair are not
    // equally far away, and slanted surfaces get faint lines and a grey film.
    let size = view.main_pass_viewport.zw;
    let uv = (floor(in.uv * size + 0.25) + 0.5) / size;
    let d = depth_at(uv);
    // The formula gives no occlusion at the far end, and the taps would
    // only confirm it.
    if d >= 1.0 {
        return vec4<f32>(1.0);
    }
    var kernel = array<vec2<f32>, 8>(
        vec2<f32>(0.538125, 0.18566),
        vec2<f32>(0.137907, 0.248642),
        vec2<f32>(0.33715, 0.567941),
        vec2<f32>(-0.69998, -0.0451144),
        vec2<f32>(0.0689631, -0.159831),
        vec2<f32>(0.0560994, 0.00695497),
        vec2<f32>(-0.0146536, 0.140278),
        vec2<f32>(0.0100199, -0.192422),
    );
    // The noise depends on the place on screen alone, so it never moves.
    let noise = fract(sin(dot(in.uv, vec2<f32>(12.9898, 78.233))) * 43758.5);
    let aspect = view.main_pass_viewport.w / view.main_pass_viewport.z;
    let nearest = max(d, 1e-6);
    var small = 0.0;
    var large = 0.0;
    for (var i = 0u; i < 8u; i = i + 1u) {
        let k = kernel[i];
        let offset = noise * vec2<f32>((k.x + k.y) * aspect, k.y - k.x);
        small = small + tap_pair(uv, offset * 0.035, d, 0.2 * nearest);
        large = large + tap_pair(uv, offset * 0.07, d, 0.1 * nearest);
    }
    let open = min(small, large) / 16.0;
    let v = 1.0 - (0.5 - open) * (1.0 - d);
    return vec4<f32>(clamp(v * v * v, 0.0, 1.0));
}

/// Seven weights, each read at 0.75 and at 2 texels a step.
fn blur(uv: vec2<f32>, direction: vec2<f32>) -> vec4<f32> {
    var weights = array<f32, 7>(
        0.129001, 0.142521, 0.151303, 0.15435, 0.151303, 0.142521, 0.129001,
    );
    let texel = direction / vec2<f32>(textureDimensions(source));
    var sum = 0.0;
    for (var i = 0u; i < 7u; i = i + 1u) {
        let shift = (f32(i) - 3.0) * texel;
        let close = textureSampleLevel(source, source_sampler, uv + shift * 0.75, 0.0).r;
        let wide = textureSampleLevel(source, source_sampler, uv + shift * 2.0, 0.0).r;
        sum = sum + weights[i] * (close + wide);
    }
    return vec4<f32>(sum * 0.5);
}

@fragment
fn blur_x(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    return blur(in.uv, vec2<f32>(1.0, 0.0));
}

@fragment
fn blur_y(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    return blur(in.uv, vec2<f32>(0.0, 1.0));
}

@fragment
fn resolve(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSampleLevel(source, source_sampler, in.uv, 0.0).r);
}
