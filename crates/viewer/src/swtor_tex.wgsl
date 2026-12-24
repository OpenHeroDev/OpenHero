// Texture access shared by the lighting modules and the surface shaders, for
// materials drawn with bindless textures and for those that are not.
//
// With `BINDLESS` a material's texture or sampler is a number: its place in
// the arrays every material of the batch shares. Without it, it is the
// texture or sampler itself. Each file that passes them on declares
// `SwtorTexture` and `SwtorSampler` the same way (an alias is not imported).

#define_import_path viewer::swtor_tex

#ifdef BINDLESS
#import bevy_render::bindless::{
    bindless_samplers_filtering,
    bindless_textures_2d,
    bindless_textures_2d_array,
}

fn tex_level(tex: u32, samp: u32, uv: vec2<f32>, level: f32) -> vec4<f32> {
    return textureSampleLevel(bindless_textures_2d[tex], bindless_samplers_filtering[samp], uv, level);
}

fn tex_sample(tex: u32, samp: u32, uv: vec2<f32>) -> vec4<f32> {
    return textureSample(bindless_textures_2d[tex], bindless_samplers_filtering[samp], uv);
}

fn tex_load(tex: u32, at: vec2<i32>) -> vec4<f32> {
    return textureLoad(bindless_textures_2d[tex], at, 0);
}

fn tex_array_level(
    tex: u32,
    samp: u32,
    uv: vec2<f32>,
    layer: i32,
    level: f32,
) -> vec4<f32> {
    return textureSampleLevel(bindless_textures_2d_array[tex], bindless_samplers_filtering[samp], uv, layer, level);
}

fn tex_array_grad(
    tex: u32,
    samp: u32,
    uv: vec2<f32>,
    layer: i32,
    dx: vec2<f32>,
    dy: vec2<f32>,
) -> vec4<f32> {
    return textureSampleGrad(
        bindless_textures_2d_array[tex],
        bindless_samplers_filtering[samp],
        uv,
        layer,
        dx,
        dy,
    );
}
#else
fn tex_level(tex: texture_2d<f32>, samp: sampler, uv: vec2<f32>, level: f32) -> vec4<f32> {
    return textureSampleLevel(tex, samp, uv, level);
}

fn tex_sample(tex: texture_2d<f32>, samp: sampler, uv: vec2<f32>) -> vec4<f32> {
    return textureSample(tex, samp, uv);
}

fn tex_load(tex: texture_2d<f32>, at: vec2<i32>) -> vec4<f32> {
    return textureLoad(tex, at, 0);
}

fn tex_array_level(
    tex: texture_2d_array<f32>,
    samp: sampler,
    uv: vec2<f32>,
    layer: i32,
    level: f32,
) -> vec4<f32> {
    return textureSampleLevel(tex, samp, uv, layer, level);
}

fn tex_array_grad(
    tex: texture_2d_array<f32>,
    samp: sampler,
    uv: vec2<f32>,
    layer: i32,
    dx: vec2<f32>,
    dy: vec2<f32>,
) -> vec4<f32> {
    return textureSampleGrad(tex, samp, uv, layer, dx, dy);
}
#endif
