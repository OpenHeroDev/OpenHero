// The game's hologram, drawn over the finished picture of the scene.
//
// The actor is first drawn with its own lit materials into a picture of its
// own, where only the surface nearest to the camera is left. This pass colours
// that picture by brightness, adds the scan lines and the bright edge, and
// lays it over the scene.
//
// The game does this on encoded colours, so the frame is encoded first and
// decoded at the end.

#import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput
#import bevy_render::view::View

struct Hologram {
    // The colour ramp from its bright end to its dark end.
    hues: array<vec4<f32>, 4>,
    scanline: vec4<f32>,
    // Seconds, started again every 4 pi, where both waves repeat.
    clock: f32,
    // How much of the hologram's colour blooms.
    bloom: f32,
    // 0 when the scene has no depth to compare with.
    has_scene_depth: u32,
    _pad: u32,
}

@group(0) @binding(0) var frame: texture_2d<f32>;
@group(0) @binding(1) var capture: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
@group(0) @binding(3) var capture_depth: texture_depth_2d;
@group(0) @binding(4) var scene_depth: texture_depth_2d;
@group(0) @binding(5) var<uniform> view: View;
@group(0) @binding(6) var<uniform> holo: Hologram;

// The share of the scene that the hologram covers.
const OPACITY: f32 = 0.6;
// Darker pixels of the actor are left out.
const DARKEST: f32 = 0.0001;
// How far to each side the edge is looked for, in pixels.
const EDGE_PIXELS: f32 = 4.0;
const EDGE_GAIN: f32 = 3.0;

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

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.299, 0.587, 0.114));
}

/// The depth of the actor at `uv`, 0 where there is no actor. Nearer is larger.
fn actor_depth(uv: vec2<f32>) -> f32 {
    if uv.x < 0.0 || uv.x >= 1.0 {
        return 0.0;
    }
    let size = vec2<f32>(textureDimensions(capture_depth));
    let pixel = clamp(floor(uv * size), vec2<f32>(0.0), size - 1.0);
    return textureLoad(capture_depth, vec2<i32>(pixel), 0);
}

/// Whether the actor is at `uv`. A blended surface, such as thin hair, writes
/// no depth and is found by its colour.
fn covered(uv: vec2<f32>) -> bool {
    if uv.x < 0.0 || uv.x >= 1.0 {
        return false;
    }
    if actor_depth(uv) > 0.0 {
        return true;
    }
    let c = textureSampleLevel(capture, linear_sampler, uv, 0.0).rgb;
    return dot(c, vec3<f32>(0.3333)) >= DARKEST;
}

/// The scene's depth at `uv`. The scene fills only a part of the texture while
/// an upscaler runs.
fn depth_of_scene(uv: vec2<f32>) -> f32 {
    let size = view.main_pass_viewport.zw;
    let pixel = view.main_pass_viewport.xy + clamp(floor(uv * size), vec2<f32>(0.0), size - 1.0);
    return textureLoad(scene_depth, vec2<i32>(pixel), 0);
}

/// The hologram's colour for a brightness from 0 to 1.
fn ramp(m: f32) -> vec3<f32> {
    let low = mix(holo.hues[3].rgb, holo.hues[2].rgb, clamp(3.0 * m, 0.0, 1.0));
    let middle = mix(low, holo.hues[1].rgb, clamp(3.0 * (m - 0.3333), 0.0, 1.0));
    return mix(middle, holo.hues[0].rgb, clamp(3.0 * (m - 0.6666), 0.0, 1.0));
}

@fragment
fn fs_main(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let scene = textureLoad(frame, vec2<i32>(in.position.xy), 0);
    let size = vec2<f32>(textureDimensions(frame));
    let down = in.position.y / size.y;

    // Now and then a part of the picture jumps one hundredth of the screen to
    // the side.
    var uv = in.uv;
    let jump = sin(2.5 * (holo.clock - 0.02 * down));
    if jump >= 0.999997 {
        uv.x = uv.x + jump * 0.02 - 0.01;
    }

    let tex = encode(textureSampleLevel(capture, linear_sampler, uv, 0.0).rgb);
    if uv.x < 0.0 || uv.x >= 1.0 || dot(tex, vec3<f32>(0.3333)) < DARKEST {
        return scene;
    }

    let beside = vec2<f32>(EDGE_PIXELS / size.x, 0.0);
    if holo.has_scene_depth != 0u {
        var depth = actor_depth(uv);
        if depth <= 0.0 {
            depth = max(actor_depth(uv - beside), actor_depth(uv + beside));
        }
        // The small allowance is for the scene's coarser depth under an
        // upscaler.
        if depth > 0.0 && depth_of_scene(in.uv) > depth * 1.002 {
            return scene;
        }
    }

    // An edge has the actor on one side only.
    let edge = select(1.0, EDGE_GAIN, covered(uv - beside) != covered(uv + beside));
    var glow = ramp(max(tex.r, max(tex.g, tex.b))) * edge;
    // A thin bright band runs down the picture.
    if sin(holo.clock - 6.0 * down) >= 0.99937 {
        glow = glow + 0.2 * holo.scanline.rgb;
    }
    let lines = 2.0 * abs(sin(in.position.y * 0.5));
    let colour = 0.5 * (tex + lines * glow);

    let one = vec3<f32>(1.0);
    let shown = min(encode(scene.rgb) * (1.0 - OPACITY) + min(colour, one), one);
    // The frame's alpha is how much of a pixel's colour blooms. The scene
    // behind the hologram does not bloom through it.
    let bloom = luma(min(colour * holo.bloom, one)) / max(luma(shown), 1e-4);
    return vec4<f32>(decode(shown), clamp(bloom, 0.0, 1.0));
}
