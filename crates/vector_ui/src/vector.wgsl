// Draws a vector picture from the distance to its outlines (`lib.rs`).
//
// Layers are mixed in sRGB, as SVG editors do, so a picture looks as it was
// drawn; only the finished pixel is turned linear for Bevy to blend.
#import bevy_ui::ui_vertex_output::UiVertexOutput

struct Paint {
    row_x: vec4<f32>,
    row_y: vec4<f32>,
    colors: array<vec4<f32>, 8>,
    offsets: array<vec4<f32>, 2>,
}

struct Part {
    bounds: vec4<f32>,
    tint: vec4<f32>,
    glow_color: vec4<f32>,
    glow: vec4<f32>,
    reveal: vec4<f32>,
    range: vec4<u32>,
    paints: vec4<u32>,
}

@group(1) @binding(0) var<uniform> size: vec4<f32>;
@group(1) @binding(1) var<storage, read> segments: array<vec4<f32>>;
@group(1) @binding(2) var<storage, read> paints: array<Paint>;
@group(1) @binding(3) var<storage, read> parts: array<Part>;

const NO_PAINT: u32 = 0xffffffffu;
const FAR: f32 = 1e20;

fn paint_at(i: u32, p: vec2<f32>) -> vec4<f32> {
    let count = u32(paints[i].row_y.w);
    if count <= 1u {
        return paints[i].colors[0];
    }
    let q = vec3(p, 1.0);
    var t = dot(paints[i].row_x.xyz, q);
    if paints[i].row_x.w > 0.5 {
        t = length(vec2(t, dot(paints[i].row_y.xyz, q)));
    }
    var color = paints[i].colors[0];
    var last = paints[i].offsets[0][0];
    for (var s = 1u; s < count; s++) {
        let offset = paints[i].offsets[s / 4u][s % 4u];
        color = mix(color, paints[i].colors[s], clamp((t - last) / max(offset - last, 1e-6), 0.0, 1.0));
        last = offset;
    }
    return color;
}

// Signed distance to the filled shape (negative inside), and distance to the
// stroke's centre line. `seam` is set when the nearest outline has the same
// side of the shape on both hands, as where a shape overlaps itself.
struct Distances {
    fill: f32,
    seam: bool,
    line: f32,
}

fn is_inside(winding: i32, flags: u32) -> bool {
    return select(winding != 0, (winding & 1) != 0, (flags & 1u) != 0u);
}

fn measure(range: vec4<u32>, p: vec2<f32>) -> Distances {
    var line = FAR;
    var closing = FAR;
    var winding = 0;
    var nearest = FAR;
    var nearest_side = 0;
    for (var i = range.x; i < range.z; i++) {
        let a = segments[i].xy;
        let b = segments[i].zw;
        let ab = b - a;
        let ap = p - a;
        let to = ap - ab * clamp(dot(ap, ab) / dot(ab, ab), 0.0, 1.0);
        let d = dot(to, to);
        if i < range.y {
            line = min(line, d);
        } else {
            closing = min(closing, d);
        }
        let side = ab.x * ap.y - ab.y * ap.x;
        if d < nearest {
            nearest = d;
            nearest_side = select(-1, 1, side > 0.0);
        }
        if a.y <= p.y {
            if b.y > p.y && side > 0.0 {
                winding++;
            }
        } else if b.y <= p.y && side < 0.0 {
            winding--;
        }
    }
    let inside = is_inside(winding, range.w);
    // Crossing a segment changes the winding by one.
    let seam = inside == is_inside(winding - nearest_side, range.w);
    let edge = sqrt(min(line, closing));
    return Distances(select(edge, -edge, inside), seam, sqrt(line));
}

// How much of a straight edge's blur reaches `d` deviations past it.
fn blurred(d: f32) -> f32 {
    // Within 0.0002 of the normal distribution's tail (Bowling et al.).
    return 1.0 / (1.0 + exp(0.07056 * d * d * d + 1.5976 * d));
}

fn over(top: vec4<f32>, alpha: f32, below: vec4<f32>) -> vec4<f32> {
    let a = top.a * alpha;
    return vec4(top.rgb * a, a) + below * (1.0 - a);
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3(2.4)), c / 12.92, c <= vec3(0.04045));
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let p = in.uv * size.xy;
    // The picture's units in one screen pixel.
    let pixel = max(0.5 * (length(dpdx(p)) + length(dpdy(p))), 1e-6);

    var out = vec4(0.0);
    for (var i = 0u; i < arrayLength(&parts); i++) {
        let bounds = parts[i].bounds;
        let tint = parts[i].tint;
        if tint.a <= 0.0 || any(p < bounds.xy - pixel) || any(p > bounds.zw + pixel) {
            continue;
        }
        let reveal = parts[i].reveal;
        let shown = clamp((p.x - reveal.x) / pixel + 0.5, 0.0, 1.0)
            * clamp((reveal.y - p.x) / pixel + 0.5, 0.0, 1.0);
        if shown <= 0.0 {
            continue;
        }
        let range = parts[i].range;
        let half_width = reveal.z;
        let fill = parts[i].paints.x;
        let stroke = parts[i].paints.y;

        let glow = parts[i].glow;
        let glow_color = parts[i].glow_color;
        // The part alone, then onto the rest at its own opacity.
        var layer = vec4(0.0);
        if glow_color.a > 0.0 {
            let source = p - glow.xy;
            let d = measure(range, source);
            // A glow is as strong as what casts it.
            var strength = 0.0;
            if fill != NO_PAINT {
                strength = blurred((d.fill - half_width) / glow.z) * paint_at(fill, source).a;
            } else if stroke != NO_PAINT {
                strength = (blurred((d.line - half_width) / glow.z)
                    - blurred((d.line + half_width) / glow.z)) * paint_at(stroke, source).a;
            }
            layer = over(glow_color, strength, layer);
        }

        let d = measure(range, p);
        if fill != NO_PAINT {
            var covered = clamp(0.5 - d.fill / pixel, 0.0, 1.0);
            if d.seam {
                covered = select(0.0, 1.0, d.fill < 0.0);
            }
            layer = over(paint_at(fill, p) * vec4(tint.rgb, 1.0), covered, layer);
        }
        if stroke != NO_PAINT {
            // A line thinner than a pixel fades instead of vanishing.
            let covered = clamp(0.5 - (d.line - half_width) / pixel, 0.0, 1.0)
                * min(2.0 * half_width / pixel, 1.0);
            layer = over(paint_at(stroke, p) * vec4(tint.rgb, 1.0), covered, layer);
        }
        layer *= shown * tint.a * reveal.w;
        out = layer + out * (1.0 - layer.a);
    }
    if out.a <= 0.0 {
        discard;
    }
    return vec4(to_linear(out.rgb / out.a), out.a);
}
