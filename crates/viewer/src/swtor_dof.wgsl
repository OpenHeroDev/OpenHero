// The game's depth of field. `near_level` makes a small blurred picture from
// the sharp one, `far_level` blurs that one again at a smaller size, and
// `composite` mixes the three by how far each pixel is out of focus.

#import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput
#import bevy_render::view::View

struct Focus {
    // The depth that is sharp, 1 / the range beyond it, 1 / the range in
    // front of it, and the strongest blur. Depths are in units of ten metres.
    ranges: vec4<f32>,
}

@group(0) @binding(0) var scene_depth: texture_depth_2d;
@group(0) @binding(1) var<uniform> view: View;
@group(0) @binding(2) var<uniform> lens: Focus;
@group(0) @binding(3) var linear_sampler: sampler;
@group(0) @binding(4) var source: texture_2d<f32>;
@group(0) @binding(5) var level_1: texture_2d<f32>;
@group(0) @binding(6) var level_2: texture_2d<f32>;

/// How far the pixel at `uv` is out of focus, 0 when it is sharp. The empty
/// sky gets the strongest blur. The depth covers only the part of its texture
/// that the main pass drew, which is smaller while an upscaler runs.
fn blur_amount(uv: vec2<f32>) -> f32 {
    let origin = view.main_pass_viewport.xy;
    let size = view.main_pass_viewport.zw;
    let pixel = clamp(floor(uv * size), vec2<f32>(0.0), size - 1.0);
    let raw = textureLoad(scene_depth, vec2<i32>(origin + pixel), 0);
    // The depth buffer holds `near / distance`, so an empty pixel holds 0.
    let depth = view.clip_from_view[3][2] / max(raw, 1e-9) * 0.1;
    let past = depth - lens.ranges.x;
    let beyond = clamp(past * lens.ranges.y, 0.0, 1.0);
    let before = clamp(-past * lens.ranges.z, 0.0, 1.0);
    return (beyond + before) * lens.ranges.w;
}

// The game blurs the picture as the screen shows it, so the passes work on
// encoded values. Brighter values than 1 keep their size.
fn encode(linear: vec3<f32>) -> vec3<f32> {
    let c = max(linear, vec3<f32>(0.0));
    let high = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, c * 12.92, c <= vec3<f32>(0.0031308));
}

fn decode(encoded: vec3<f32>) -> vec3<f32> {
    let c = max(encoded, vec3<f32>(0.0));
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, c / 12.92, c <= vec3<f32>(0.04045));
}

const TAPS: u32 = 7u;

fn blur_offset(i: u32) -> vec2<f32> {
    var offsets = array<vec2<f32>, 7>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(2.0, 0.0),
        vec2<f32>(-2.0, 0.0),
        vec2<f32>(-1.0, -2.0),
        vec2<f32>(1.0, -2.0),
        vec2<f32>(-1.0, 2.0),
        vec2<f32>(1.0, 2.0),
    );
    return offsets[i];
}

/// A tap's share of the blur. Bright taps count more. A tap that is clearly
/// sharper than the centre counts almost nothing, so that a sharp face does
/// not smear into the background behind it.
fn tap_weight(i: u32, colour: vec3<f32>, amount: f32, centre: f32) -> f32 {
    let bright = 0.5 * (colour.r + colour.g + colour.b) + 0.5;
    if i == 0u {
        return 3.0603 * bright * bright;
    }
    let spread = clamp(amount / max(centre, 1e-4) - 0.75, 0.0, 1.0) * 4.0 + 0.01;
    return bright * bright * spread * spread;
}

@fragment
fn near_level(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(source));
    let centre = blur_amount(in.uv);
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var i = 0u; i < TAPS; i = i + 1u) {
        let uv = in.uv + blur_offset(i) * texel;
        let colour = encode(textureSampleLevel(source, linear_sampler, uv, 0.0).rgb);
        let amount = blur_amount(uv);
        let weight = tap_weight(i, colour, amount, centre);
        sum = sum + weight * vec4<f32>(colour, amount);
        total = total + weight;
    }
    return sum / total;
}

@fragment
fn far_level(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(source));
    let centre = textureSampleLevel(source, linear_sampler, in.uv, 0.0).a;
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var i = 0u; i < TAPS; i = i + 1u) {
        let tap = textureSampleLevel(source, linear_sampler, in.uv + blur_offset(i) * texel, 0.0);
        let weight = tap_weight(i, tap.rgb, tap.a, centre);
        sum = sum + weight * tap;
        total = total + weight;
    }
    return sum / total;
}

/// The plain average of seven taps, which hides the pixels of a small level.
fn smooth_level(level: texture_2d<f32>, uv: vec2<f32>) -> vec3<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(level));
    var offsets = array<vec2<f32>, 7>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(-1.0, 0.0),
        vec2<f32>(-0.5, -1.0),
        vec2<f32>(0.5, -1.0),
        vec2<f32>(-0.5, 1.0),
        vec2<f32>(0.5, 1.0),
    );
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i < TAPS; i = i + 1u) {
        sum = sum + textureSampleLevel(level, linear_sampler, uv + offsets[i] * texel, 0.0).rgb;
    }
    return sum / 7.0;
}

@fragment
fn composite(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let sharp = textureSampleLevel(source, linear_sampler, in.uv, 0.0);
    let amount = blur_amount(in.uv);
    if amount < 0.002 {
        return sharp;
    }
    let first = smooth_level(level_1, in.uv);
    var colour = first;
    // The second level is only drawn when the blur can pass one half.
    if amount > 0.5 {
        colour = mix(first, smooth_level(level_2, in.uv), clamp(2.0 * amount - 1.0, 0.0, 1.0));
    } else {
        colour = mix(encode(sharp.rgb), first, clamp(2.0 * amount, 0.0, 1.0));
    }
    // The bloom pass reads its mask from the alpha of the sharp picture.
    return vec4<f32>(decode(colour), sharp.a);
}
