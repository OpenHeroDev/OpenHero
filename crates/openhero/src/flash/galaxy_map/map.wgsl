// Draws the galaxy map's shapes, pictures, text, blends and filters.
//
// All colours are sRGB values, because Flash blends those. Every texture that
// is read or written here holds premultiplied colours. `map_present.wgsl`
// turns the finished picture into linear light. Only `straight` writes another
// kind of colours, for the sheet of the shared controls.

struct Params {
    // A scene keeps the change from the window's pixels to the target in the
    // first entry, as a factor and an offset. The filters keep their numbers
    // here.
    at: array<vec4<f32>, 6>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(1) @binding(0) var first_texture: texture_2d<f32>;
@group(1) @binding(1) var first_sampler: sampler;
// What is below a blended layer, or what casts a shadow.
@group(2) @binding(0) var second_texture: texture_2d<f32>;

// What fills a triangle. Anything else is a colour.
const PICTURE: u32 = 1u;
const LINEAR: u32 = 2u;
const RADIAL: u32 = 3u;

struct SceneVertex {
    @location(0) at: vec2<f32>,
    // The place in the picture or in the gradient.
    @location(1) uv: vec2<f32>,
    @location(2) colour: vec4<f32>,
    @location(3) kind: u32,
    // The rest belongs to the whole instance.
    @location(4) turn: vec4<f32>,
    @location(5) shift: vec2<f32>,
    @location(6) mul: vec4<f32>,
    @location(7) add: vec4<f32>,
}

struct ScenePixel {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) colour: vec4<f32>,
    @location(2) @interpolate(flat) kind: u32,
    @location(3) @interpolate(flat) mul: vec4<f32>,
    @location(4) @interpolate(flat) add: vec4<f32>,
}

@vertex
fn scene_vertex(in: SceneVertex) -> ScenePixel {
    let at = mat2x2<f32>(in.turn.xy, in.turn.zw) * in.at + in.shift;
    var out: ScenePixel;
    out.position = vec4<f32>(at * params.at[0].xy + params.at[0].zw, 0.0, 1.0);
    out.uv = in.uv;
    out.colour = in.colour;
    out.kind = in.kind;
    out.mul = in.mul;
    out.add = in.add;
    return out;
}

// The colour of a pixel after its colour change, premultiplied.
fn scene_colour(in: ScenePixel) -> vec4<f32> {
    // A gradient is a row of 256 colours. Its ends lie on the middles of the
    // first and the last one.
    let along = clamp(select(in.uv.x, length(in.uv), in.kind == RADIAL), 0.0, 1.0);
    let ramp = vec2<f32>((along * 255.0 + 0.5) / 256.0, 0.5);
    let uv = select(in.uv, ramp, in.kind == LINEAR || in.kind == RADIAL);
    let texel = textureSampleBias(first_texture, first_sampler, uv, params.at[1].x);
    var straight = in.colour;
    if in.kind != 0u {
        // The colour change never shows where a picture is empty.
        if texel.a <= 0.0 {
            return vec4<f32>(0.0);
        }
        straight = vec4<f32>(texel.rgb / texel.a, texel.a) * in.colour;
    }
    let changed = clamp(straight * in.mul + in.add, vec4<f32>(0.0), vec4<f32>(1.0));
    return vec4<f32>(changed.rgb * changed.a, changed.a);
}

@fragment
fn scene(in: ScenePixel) -> @location(0) vec4<f32> {
    return scene_colour(in);
}

// A mask only writes to the stencil buffer.
@fragment
fn mask() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0);
}

// Puts a blended colour together. `mixed` is the blend's result where both
// pictures are solid.
fn blend(above: vec4<f32>, below: vec4<f32>, mixed: vec3<f32>) -> vec4<f32> {
    let colour = above.rgb * (1.0 - below.a) + below.rgb * (1.0 - above.a)
        + mixed * above.a * below.a;
    return vec4<f32>(colour, above.a + below.a * (1.0 - above.a));
}

fn below_at(in: ScenePixel) -> vec4<f32> {
    return textureLoad(second_texture, vec2<i32>(in.position.xy), 0);
}

fn straight_rgb(colour: vec4<f32>) -> vec3<f32> {
    return colour.rgb / max(colour.a, 1e-6);
}

@fragment
fn scene_multiply(in: ScenePixel) -> @location(0) vec4<f32> {
    let above = scene_colour(in);
    let below = below_at(in);
    return blend(above, below, straight_rgb(above) * straight_rgb(below));
}

@fragment
fn scene_darken(in: ScenePixel) -> @location(0) vec4<f32> {
    let above = scene_colour(in);
    let below = below_at(in);
    return blend(above, below, min(straight_rgb(above), straight_rgb(below)));
}

@fragment
fn scene_lighten(in: ScenePixel) -> @location(0) vec4<f32> {
    let above = scene_colour(in);
    let below = below_at(in);
    return blend(above, below, max(straight_rgb(above), straight_rgb(below)));
}

struct FullPixel {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// One triangle that covers the whole target.
@vertex
fn full_vertex(@builtin(vertex_index) index: u32) -> FullPixel {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: FullPixel;
    out.position = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn copy(in: FullPixel) -> @location(0) vec4<f32> {
    return textureSampleLevel(first_texture, first_sampler, in.uv, 0.0);
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

// Turns a finished picture into one that an ordinary interface node can show.
// Its colours are no longer multiplied by their alpha. The target stores sRGB
// and encodes the linear colours that are returned here.
@fragment
fn straight(in: FullPixel) -> @location(0) vec4<f32> {
    let at = vec2<i32>(in.position.xy);
    let here = textureLoad(first_texture, at, 0);
    if here.a > 0.0 {
        let colour = clamp(here.rgb / here.a, vec3<f32>(0.0), vec3<f32>(1.0));
        return vec4<f32>(to_linear(colour), here.a);
    }
    // A clear pixel takes the colour of its neighbours. Without it, a picture
    // that is drawn at another size would get a dark edge.
    let last = vec2<i32>(textureDimensions(first_texture)) - vec2<i32>(1);
    var sum = vec4<f32>(0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let beside = clamp(at + vec2<i32>(x, y), vec2<i32>(0), last);
            sum += textureLoad(first_texture, beside, 0);
        }
    }
    if sum.a <= 0.0 {
        return vec4<f32>(0.0);
    }
    let colour = clamp(sum.rgb / sum.a, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(to_linear(colour), 0.0);
}

// One pass of Flash's box blur along one axis. The first entry has the step to
// the next pixel, the box's width and its whole pixels on one side. The second
// has the share of the outer pixels, and the last sample's place and weight.
// Samples between two pixels read both at once.
@fragment
fn blur(in: FullPixel) -> @location(0) vec4<f32> {
    let one = params.at[0].xy;
    let full = params.at[0].z;
    let whole = params.at[0].w;
    let outer = params.at[1].x;
    let start = in.uv - one * whole;
    var sum = textureSampleLevel(first_texture, first_sampler, start - one, 0.0) * outer;
    for (var i = 0.5; i < whole * 2.0; i += 2.0) {
        sum += textureSampleLevel(first_texture, first_sampler, start + one * i, 0.0) * 2.0;
    }
    let last = start + one * (whole * 2.0 + params.at[1].y);
    sum += textureSampleLevel(first_texture, first_sampler, last, 0.0) * params.at[1].z;
    // Rounding down lets a wide blur fade out fully, as Flash's does.
    return floor(sum / full * 255.0 + 0.001) / 255.0;
}

// Puts a shadow or a glow below the picture that casts it. The first texture
// is that picture after its blur. The first entry has the colour. The second
// has the shadow's distance and its strength.
@fragment
fn shadow(in: FullPixel) -> @location(0) vec4<f32> {
    let uv = in.uv - params.at[1].xy;
    let thrown = textureSampleLevel(first_texture, first_sampler, uv, 0.0).a;
    let inside = all(uv >= vec2<f32>(0.0)) && all(uv <= vec2<f32>(1.0));
    let cover = select(0.0, clamp(thrown * params.at[1].z, 0.0, 1.0), inside);
    let above = textureLoad(second_texture, vec2<i32>(in.position.xy), 0);
    let alpha = params.at[0].a * cover;
    return above + vec4<f32>(params.at[0].rgb, 1.0) * alpha * (1.0 - above.a);
}

// A colour matrix. Each of the first four entries makes one channel. The fifth
// is added.
@fragment
fn colours(in: FullPixel) -> @location(0) vec4<f32> {
    let plain = textureSampleLevel(first_texture, first_sampler, in.uv, 0.0);
    let straight = vec4<f32>(straight_rgb(plain), plain.a);
    let made = vec4<f32>(
        dot(params.at[0], straight),
        dot(params.at[1], straight),
        dot(params.at[2], straight),
        dot(params.at[3], straight),
    ) + params.at[4];
    let clamped = clamp(made, vec4<f32>(0.0), vec4<f32>(1.0));
    return vec4<f32>(clamped.rgb * clamped.a, clamped.a);
}
