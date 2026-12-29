// The game's depth of field, drawn finer than the game draws it.
//
// `half_level` makes a picture of half the size, `first_level` and
// `second_level` make two smaller and softer ones, and `composite` mixes them
// with the sharp picture by how far each pixel is out of focus.
//
// The passes and what each of their pixels reads, for a window of 1920x1080:
//   half_level    960x540   4 colours, 16 depths
//   first_level   467x263   7 colours, only when the blur can pass 0.25
//   second_level  250x141   7 colours, only when the blur can pass 0.5
//   composite     1920x1080 4 depths and 1, 5 or 9 colours
//
// The game has no half level. Its first level skips most of the sharp
// picture's pixels, so fine detail flickers there, and it mixes a hardly
// blurred pixel with a picture 4 times smaller, which looks like haze. The
// smaller levels keep the game's sizes at this shape of window. The reach of
// the taps is chosen so that both levels spread a point as far as the game's
// do: by about 3.7 and 8.3 pixels (standard deviation) at 1920x1080.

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
@group(0) @binding(5) var level_half: texture_2d<f32>;
@group(0) @binding(6) var level_1: texture_2d<f32>;
@group(0) @binding(7) var level_2: texture_2d<f32>;

// The amounts of blur that show the half level alone and the first level
// alone. `level_shares` in swtor_dof.rs does the same sum as `composite`, and
// a test keeps these two numbers the same as the ones there.
const HALF_ALONE: f32 = 0.25;
const FIRST_ALONE: f32 = 0.5;

/// How far one pixel of the depth is out of focus, 0 when it is sharp. The
/// empty sky gets the strongest blur.
fn pixel_amount(pixel: vec2<f32>) -> f32 {
    let raw = textureLoad(scene_depth, vec2<i32>(pixel), 0);
    // The depth buffer holds `near / distance`, so an empty pixel holds 0.
    let depth = view.clip_from_view[3][2] / max(raw, 1e-9) * 0.1;
    let past = depth - lens.ranges.x;
    let beyond = clamp(past * lens.ranges.y, 0.0, 1.0);
    let before = clamp(-past * lens.ranges.z, 0.0, 1.0);
    return (beyond + before) * lens.ranges.w;
}

/// How far the picture at `uv` is out of focus. The depth covers only the part
/// of its texture that the main pass drew, which is smaller while an upscaler
/// runs. The amounts of the four nearest depth pixels are mixed, so that an
/// edge has no steps. The depths themselves are not mixed, because a depth
/// between a face and the wall behind it belongs to neither.
fn blur_amount(uv: vec2<f32>) -> f32 {
    let origin = view.main_pass_viewport.xy;
    let size = view.main_pass_viewport.zw;
    // DLSS moves the whole drawn picture by a part of a pixel each frame and
    // takes that out of the colours, but not out of the depth. The move is in
    // the third column of the projection, which is otherwise empty. A point
    // ends up at that much less than its own place, because the column is
    // multiplied by the negative view depth and divided by the positive one.
    // Down is positive in `uv` and negative in clip space.
    let moved = uv + vec2<f32>(-0.5, 0.5) * view.clip_from_view[2].xy;
    let at = moved * size - 0.5;
    let low = floor(at);
    // A place within a hundredth of a pixel's centre reads that pixel alone.
    // Without an upscaler, each pixel of the picture has its own depth.
    let f = clamp((at - low - 0.01) / 0.98, vec2<f32>(0.0), vec2<f32>(1.0));
    let last = size - 1.0;
    let a = origin + clamp(low, vec2<f32>(0.0), last);
    let b = origin + clamp(low + 1.0, vec2<f32>(0.0), last);
    let top = mix(pixel_amount(a), pixel_amount(vec2<f32>(b.x, a.y)), f.x);
    let bottom = mix(pixel_amount(vec2<f32>(a.x, b.y)), pixel_amount(b), f.x);
    // Rounding must not lift the amount past the strongest blur, because the
    // levels beyond it are not drawn.
    return min(mix(top, bottom, f.y), lens.ranges.w);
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

// The levels hold each colour multiplied by its weight, and the weight in the
// alpha. The weight is how far the pixel is out of focus, plus a little. Any
// average of such pixels, a texture filter's too, then counts a blurred pixel
// more than a sharp one, so a sharp face does not leak into the blurred
// background around it. The little extra keeps a colour where all is sharp.
const SHARP_WEIGHT: f32 = 0.01;

struct Blurred {
    colour: vec3<f32>,
    amount: f32,
}

fn unpack(held: vec4<f32>) -> Blurred {
    let weight = max(held.a, 1e-4);
    return Blurred(held.rgb / weight, max(held.a - SHARP_WEIGHT, 0.0));
}

@fragment
fn half_level(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    // `position` counts this level's pixels, so this is the size of one.
    let texel = in.uv / in.position.xy;
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var i = 0u; i < 4u; i = i + 1u) {
        // Each tap lies between four pixels of the sharp picture. Together
        // they take in all the 16 pixels around this one.
        let corner = vec2<f32>(f32(i & 1u), f32(i >> 1u)) - 0.5;
        let uv = in.uv + corner * texel;
        let colour = encode(textureSampleLevel(source, linear_sampler, uv, 0.0).rgb);
        // A single pixel much brighter than white counts less, or it would
        // flicker and grow into a block in the smaller levels.
        let calm = 1.0 / max(max(colour.r, max(colour.g, colour.b)), 1.0);
        let weight = blur_amount(uv) + SHARP_WEIGHT;
        sum = sum + calm * vec4<f32>(colour * weight, weight);
        total = total + calm;
    }
    return sum / total;
}

/// Seven taps of `source` around `uv`: the centre and a ring of six. `reach`
/// is the ring's radius.
fn blur_level(uv: vec2<f32>, reach: vec2<f32>) -> vec4<f32> {
    var offsets = array<vec2<f32>, 7>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(-1.0, 0.0),
        vec2<f32>(-0.5, -1.0),
        vec2<f32>(0.5, -1.0),
        vec2<f32>(-0.5, 1.0),
        vec2<f32>(0.5, 1.0),
    );
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var i = 0u; i < 7u; i = i + 1u) {
        let tap = textureSampleLevel(source, linear_sampler, uv + offsets[i] * reach, 0.0);
        let colour = unpack(tap).colour;
        // Bright taps count more, as in the game. Nothing counts more than
        // white, which keeps a glint from taking over all the taps.
        let bright = min(0.5 * (colour.r + colour.g + colour.b) + 0.5, 2.0);
        var weight = bright * bright;
        if i == 0u {
            weight = weight * 3.0;
        }
        sum = sum + weight * tap;
        total = total + weight;
    }
    return sum / total;
}

@fragment
fn first_level(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    return blur_level(in.uv, in.uv / in.position.xy);
}

@fragment
fn second_level(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    return blur_level(in.uv, 1.3 * in.uv / in.position.xy);
}

/// A level enlarged with a cubic B-spline, which leaves no trace of the
/// level's pixels. Four bilinear reads give the 16 pixels it needs.
fn smooth_level(level: texture_2d<f32>, uv: vec2<f32>) -> Blurred {
    let size = vec2<f32>(textureDimensions(level));
    let at = uv * size - 0.5;
    let low = floor(at);
    let f = at - low;
    let g = 1.0 - f;
    // The weights of the pixels at -1, 0, 1 and 2 from `low`.
    let w0 = g * g * g / 6.0;
    let w1 = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
    let w3 = f * f * f / 6.0;
    let w2 = 1.0 - w0 - w1 - w3;
    // One read takes two pixels, from the place between them that weights
    // them right.
    let before = w0 + w1;
    let after = w2 + w3;
    let a = (low - 0.5 + w1 / before) / size;
    let b = (low + 1.5 + w3 / after) / size;
    let top = before.x * textureSampleLevel(level, linear_sampler, a, 0.0)
        + after.x * textureSampleLevel(level, linear_sampler, vec2<f32>(b.x, a.y), 0.0);
    let bottom = before.x * textureSampleLevel(level, linear_sampler, vec2<f32>(a.x, b.y), 0.0)
        + after.x * textureSampleLevel(level, linear_sampler, b, 0.0);
    return unpack(before.y * top + after.y * bottom);
}

@fragment
fn composite(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let sharp = textureSampleLevel(source, linear_sampler, in.uv, 0.0);
    let amount = blur_amount(in.uv);
    if amount < 0.002 {
        return sharp;
    }
    var colour = vec3<f32>(0.0);
    // The first level is only drawn when the blur can pass `HALF_ALONE`, and
    // the second one only when it can pass `FIRST_ALONE`.
    if amount <= HALF_ALONE {
        let blurred = smooth_level(level_half, in.uv);
        let share = amount / HALF_ALONE;
        // A pixel much sharper than those around it, such as the edge of a
        // face, takes less of the blurred picture, which holds mostly the
        // background there. This fades out as the pixel gets blurred itself.
        let alike = min((amount + SHARP_WEIGHT) / (blurred.amount + SHARP_WEIGHT), 1.0);
        colour = mix(encode(sharp.rgb), blurred.colour, share * mix(alike, 1.0, share));
    } else if amount <= FIRST_ALONE {
        let share = (amount - HALF_ALONE) / (FIRST_ALONE - HALF_ALONE);
        colour = mix(
            smooth_level(level_half, in.uv).colour,
            smooth_level(level_1, in.uv).colour,
            share,
        );
    } else {
        let share = clamp((amount - FIRST_ALONE) / (1.0 - FIRST_ALONE), 0.0, 1.0);
        colour = mix(
            smooth_level(level_1, in.uv).colour,
            smooth_level(level_2, in.uv).colour,
            share,
        );
    }
    // The bloom pass reads its mask from the alpha of the sharp picture.
    return vec4<f32>(decode(colour), sharp.a);
}
