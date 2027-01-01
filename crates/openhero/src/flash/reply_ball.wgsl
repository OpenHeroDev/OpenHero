// The ball of light that the stick moves in a conversation (`reply_stick.rs`).
//
// It has no edge. A nearly white core lies in a ball of the colour, and a glow
// around the ball fades to nothing before the node ends. The output is
// premultiplied: the glow covers less than it shines, so it brightens what is
// behind it. The ball itself covers what is behind it, so it can also be seen
// in front of something bright.
//
// The ball can fade. Then a wider glow is left, which keeps off the middle, so
// that a sign that stands there can be seen.
#import bevy_render::globals::Globals
#import bevy_ui::ui_vertex_output::UiVertexOutput

@group(0) @binding(1) var<uniform> globals: Globals;
struct Ball {
    // The colour in linear light, and in `w` how far the glow reaches, in radii
    // of the ball.
    look: vec4<f32>,
    // 0 for the whole ball and 1 for the glow alone.
    faded: f32,
}
@group(1) @binding(0) var<uniform> ball: Ball;

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let color = ball.look.rgb;
    let reach = ball.look.w;
    let faded = ball.faded;
    // The place from the middle, in radii of the ball. The tiny step to the
    // side keeps the middle itself from having no direction.
    let place = (in.uv * 2.0 - 1.0) * reach + vec2(1e-5, 0.0);
    let away = length(place);
    let turn = atan2(place.y, place.x);
    let time = globals.time;

    // Arms of light wind around the ball. Each drifts at its own pace.
    let arms = (sin(2.0 * turn + 2.4 * away - 1.1 * time)
        + sin(3.0 * turn - 3.0 * away + 0.8 * time + 1.7)
        + 0.6 * sin(5.0 * turn + 1.8 * away + 1.7 * time + 0.6)) / 2.6;
    // The ball swells and shrinks by 4%, and the arms move its soft edge.
    let size = (1.0 + 0.04 * sin(2.0 * time)) * (1.0 + 0.05 * arms * smoothstep(0.15, 0.8, away));
    let r = away / size;

    let core = (1.0 - faded) * exp(-pow(r / 0.6, 2.2));
    let body = (1.0 - faded) * exp(-pow(r / 1.15, 3.4));
    let glow = pow(saturate(1.0 - away / reach), 4.0 - 1.6 * faded)
        * (1.0 + 0.55 * arms * smoothstep(0.6, 1.5, away))
        * (1.0 - faded * (1.0 - smoothstep(0.3, 1.5, away)));

    // The core is hot, and the glow has a deeper colour than the ball.
    let light = body * color
        + 0.8 * core * mix(color, vec3(1.0), 0.6)
        + 1.4 * glow * (1.0 - 0.5 * body) * pow(color, vec3(1.25));
    let cover = saturate(0.96 * body + glow * (1.0 - body));
    return vec4(light, cover);
}
