// SWTOR's hover glow: a thin rim just outside the hovered body's silhouette,
// from the mask its camera drew (`hover_glow.rs`).
#import bevy_ui::ui_vertex_output::UiVertexOutput

@group(1) @binding(0) var mask: texture_2d<f32>;
@group(1) @binding(1) var mask_sampler: sampler;
@group(1) @binding(2) var<uniform> color: vec4<f32>;
@group(1) @binding(3) var<uniform> uv_rect: vec4<f32>;

const OFFSETS: array<vec2<f32>, 12> = array<vec2<f32>, 12>(
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.8660254, 0.5),
    vec2<f32>(0.5, 0.8660254),
    vec2<f32>(0.0, 1.0),
    vec2<f32>(-0.5, 0.8660254),
    vec2<f32>(-0.8660254, 0.5),
    vec2<f32>(-1.0, 0.0),
    vec2<f32>(-0.8660254, -0.5),
    vec2<f32>(-0.5, -0.8660254),
    vec2<f32>(0.0, -1.0),
    vec2<f32>(0.5, -0.8660254),
    vec2<f32>(0.8660254, -0.5),
);

fn mask_occupancy(sample_uv: vec2<f32>) -> f32 {
    let s = textureSample(mask, mask_sampler, sample_uv);
    // Weapons use StandardMaterial (alpha = 1), while SWTOR character shaders
    // write bloom mask to alpha (0 on non-blooming armor/skin) and non-zero RGB.
    // Smoothly ramp above the empty clear value to preserve bilinear edge AA.
    let m = max(s.a, max(s.r, max(s.g, s.b)));
    return smoothstep(0.0001, 0.0005, m);
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let uv = uv_rect.xy + in.uv * uv_rect.zw;
    // Mask is rendered at half window resolution; scale texel step by 0.5 to
    // preserve the full-resolution screen-space rim thickness.
    let texel = 0.5 / vec2<f32>(textureDimensions(mask));
    let here = mask_occupancy(uv);
    if here >= 0.99 {
        discard;
    }
    var near = 0.0;
    for (var i = 0; i < 12; i = i + 1) {
        let o = OFFSETS[i] * texel;
        near = max(near, mask_occupancy(uv + o * 0.9));
        near = max(near, 0.45 * mask_occupancy(uv + o * 1.8));
    }
    let rim = clamp(near - here, 0.0, 1.0);
    return vec4<f32>(color.rgb, color.a * rim);
}
