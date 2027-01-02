// Puts the finished galaxy map on the screen.
//
// The map's texture holds premultiplied sRGB colours. The interface is drawn
// into a linear target, so each pixel is turned into linear light here, once.
#import bevy_ui::ui_vertex_output::UiVertexOutput

@group(1) @binding(0) var map_texture: texture_2d<f32>;
@group(1) @binding(1) var map_sampler: sampler;

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let colour = textureSample(map_texture, map_sampler, in.uv);
    return vec4<f32>(to_linear(colour.rgb), colour.a);
}
