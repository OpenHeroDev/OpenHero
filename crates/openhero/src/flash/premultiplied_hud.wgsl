// Premultiplied alpha compositing for Ruffle's Flash HUD and nameplate textures.
// The texture stores premultiplied sRGB bytes viewed as Rgba8UnormSrgb, so
// hardware sampling decodes sRGB to linear and the pipeline blends with
// (One, OneMinusSrcAlpha).
#import bevy_ui::ui_vertex_output::UiVertexOutput

@group(1) @binding(0) var hud_texture: texture_2d<f32>;
@group(1) @binding(1) var hud_sampler: sampler;

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    return textureSample(hud_texture, hud_sampler, in.uv);
}
