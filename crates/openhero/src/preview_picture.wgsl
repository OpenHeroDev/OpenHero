// The character preview on Bevy UI. In a preview the character shaders write
// their coverage into the picture's alpha (`swtor_output_bloom_alpha`), so
// black hair and dark cloth are as solid as the rest. A glow adds light and no
// coverage, so its brightness counts instead.
#import bevy_ui::ui_vertex_output::UiVertexOutput

@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var picture_sampler: sampler;

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let c = textureSample(picture, picture_sampler, in.uv);
    let peak = max(c.r, max(c.g, c.b));
    let alpha = max(c.a, smoothstep(0.002, 0.035, peak));
    // The picture was drawn over black, so its colour already holds the
    // coverage; the blend multiplies by it once more.
    return vec4<f32>(c.rgb / max(alpha, 0.001), alpha);
}
