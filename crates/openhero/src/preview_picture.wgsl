// The character preview on Bevy UI. The character shaders keep their bloom
// amount in the picture's alpha, so its alpha is not coverage: every texel
// that is not the clear colour (black) is drawn solid, as
// `flash_hud::live_image` does for the HUD's own previews.
#import bevy_ui::ui_vertex_output::UiVertexOutput

@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var picture_sampler: sampler;

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let c = textureSample(picture, picture_sampler, in.uv);
    let peak = max(c.r, max(c.g, c.b));
    let alpha = smoothstep(0.002, 0.035, peak);
    return vec4<f32>(c.rgb, alpha);
}
