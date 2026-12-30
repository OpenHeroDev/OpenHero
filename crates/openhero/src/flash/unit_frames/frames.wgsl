// Draws one cast bar or one nameplate in a single pass.
//
// The uniform holds a list of rectangles from the back to the front. Each
// pixel walks the list and blends the rectangles that cover it. The blending
// is done on sRGB values, as Flash does it. Only the finished pixel is turned
// into linear light, because the interface is drawn into a linear target. The
// Flash HUD's own picture goes through the same step when it is sampled, so
// both look the same.
#import bevy_ui::ui_vertex_output::UiVertexOutput

struct Item {
    // Left, top, right and bottom, in the symbol's pixels.
    rect: vec4<f32>,
    // Nothing is drawn outside of this.
    clip: vec4<f32>,
    // The part of the texture, from 0 to 1.
    part: vec4<f32>,
    // Where the fixed ends of a stretched picture end, on the screen and in
    // the picture.
    cuts_x: vec4<f32>,
    cuts_y: vec4<f32>,
    mul: vec4<f32>,
    add: vec4<f32>,
    // The texture (0 none, 1 the shared atlas, 2 the list's own), whether the
    // item only brightens, and whether it is mirrored along x and y.
    info: vec4<f32>,
}

struct Frame {
    // The corner and the size of the node, in the symbol's pixels.
    area: vec4<f32>,
    // The number of items in x.
    count: vec4<f32>,
    items: array<Item, 24>,
}

@group(1) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(1) var atlas_texture: texture_2d<f32>;
@group(1) @binding(2) var atlas_sampler: sampler;
@group(1) @binding(3) var own_texture: texture_2d<f32>;
@group(1) @binding(4) var own_sampler: sampler;

// The place in a picture for a place on the screen, both from 0 to 1.
fn slice(at: f32, cuts: vec4<f32>) -> f32 {
    if at < cuts.x {
        return at / cuts.x * cuts.z;
    }
    if at > cuts.y {
        return 1.0 - (1.0 - at) / (1.0 - cuts.y) * (1.0 - cuts.w);
    }
    return cuts.z + (at - cuts.x) / max(cuts.y - cuts.x, 1e-6) * (cuts.w - cuts.z);
}

// How much of a pixel lies inside a rectangle.
fn inside(p: vec2<f32>, rect: vec4<f32>, pixels: vec2<f32>) -> f32 {
    let low = clamp((p - rect.xy) * pixels + 0.5, vec2(0.0), vec2(1.0));
    let high = clamp((rect.zw - p) * pixels + 0.5, vec2(0.0), vec2(1.0));
    return low.x * low.y * high.x * high.y;
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3(2.4));
    return select(high, low, c <= vec3(0.04045));
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let p = frame.area.xy + in.uv * frame.area.zw;
    // Screen pixels for each of the symbol's pixels.
    let pixels = 1.0 / max(fwidth(p), vec2(1e-6));
    var out = vec4(0.0);
    let count = u32(frame.count.x);
    for (var i = 0u; i < count; i++) {
        let rect = frame.items[i].rect;
        let cover = inside(p, rect, pixels) * inside(p, frame.items[i].clip, pixels);
        if cover <= 0.0 {
            continue;
        }
        let info = frame.items[i].info;
        // Premultiplied, as the pictures are stored.
        var source = vec4(1.0);
        if info.x > 0.5 {
            var at = clamp((p - rect.xy) / (rect.zw - rect.xy), vec2(0.0), vec2(1.0));
            at = select(at, 1.0 - at, info.zw > vec2(0.5));
            let cut = vec2(slice(at.x, frame.items[i].cuts_x), slice(at.y, frame.items[i].cuts_y));
            let uv = mix(frame.items[i].part.xy, frame.items[i].part.zw, cut);
            if info.x < 1.5 {
                source = textureSampleLevel(atlas_texture, atlas_sampler, uv, 0.0);
            } else {
                source = textureSampleLevel(own_texture, own_sampler, uv, 0.0);
            }
        }
        // Flash changes the straight colour, not the premultiplied one.
        if source.a <= 0.0 {
            continue;
        }
        let straight = vec4(source.rgb / source.a, source.a);
        let tinted = clamp(straight * frame.items[i].mul + frame.items[i].add, vec4(0.0), vec4(1.0));
        let colour = vec4(tinted.rgb * tinted.a, tinted.a) * cover;
        // A brightening item leaves the alpha as it is.
        let keep = select(1.0 - colour.a, 1.0, info.y > 0.5);
        let alpha = select(colour.a, 0.0, info.y > 0.5);
        out = min(out * keep + vec4(colour.rgb, alpha), vec4(1.0));
    }
    if out.a <= 0.0 && all(out.rgb <= vec3(0.0)) {
        discard;
    }
    return vec4(to_linear(out.rgb), out.a);
}
