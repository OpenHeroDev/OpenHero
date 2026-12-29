#define_import_path bevy_pbr::spot_shadow

// OpenHero change: this whole file is new. It projects a world position into the
// shadow map of a spot light and samples the spot shadow texture.

#import bevy_pbr::mesh_view_bindings as view_bindings

struct SpotShadowView {
    clip_from_world: mat4x4<f32>,
    // xy = offset, zw = scale, from tile uv to layer uv
    atlas: vec4<f32>,
    // x = 1 / tile width in texels, y = constant bias, z = layer,
    // w = 1 when the light has a `SpotLightShadowProjection`
    params: vec4<f32>,
}

struct SpotShadowPoint {
    // 0 to 1 inside the tile, v down
    uv: vec2<f32>,
    // reverse Z reference depth, without the constant bias
    depth: f32,
    // false behind the light or nearer than the near plane
    valid: bool,
}

// Returns the shadow map of a spot light whose shadow flag is set. `light_id` is
// its index in `clustered_lights`.
fn spot_shadow_view(light_id: u32) -> SpotShadowView {
    let index = u32(i32(light_id) + view_bindings::lights.spot_light_shadowmap_offset);
    let data = &view_bindings::spot_shadow_views[index];
    var shadow: SpotShadowView;
    shadow.clip_from_world = (*data).clip_from_world;
    shadow.atlas = (*data).atlas;
    shadow.params = (*data).params;
    return shadow;
}

fn spot_shadow_project(shadow: SpotShadowView, world_position: vec3<f32>) -> SpotShadowPoint {
    let clip = shadow.clip_from_world * vec4<f32>(world_position, 1.0);
    var projected: SpotShadowPoint;
    projected.uv = vec2<f32>(0.5, 0.5);
    projected.depth = 0.0;
    projected.valid = clip.w > 0.0 && clip.z <= clip.w;
    if (projected.valid) {
        projected.uv = clip.xy / clip.w * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
        projected.depth = clip.z / clip.w;
    }
    return projected;
}

// Converts tile uv to layer uv. The uv is clamped half a texel inside the tile,
// so that a bilinear lookup cannot read the neighbouring tile.
fn spot_shadow_layer_uv(shadow: SpotShadowView, uv: vec2<f32>) -> vec2<f32> {
    let half_texel = 0.5 * shadow.params.x;
    let clamped = clamp(uv, vec2<f32>(half_texel), vec2<f32>(1.0 - half_texel));
    return shadow.atlas.xy + clamped * shadow.atlas.zw;
}

// One bilinear hardware comparison (1 = lit). `uv` is tile uv.
fn spot_shadow_compare(shadow: SpotShadowView, uv: vec2<f32>, depth: f32) -> f32 {
    let layer_uv = spot_shadow_layer_uv(shadow, uv);
    // A supplied projection has a finite far plane. The empty map holds a depth of
    // 0, so a negative reference depth would put everything past it in shadow.
    let reference = select(depth, max(depth, 0.0), shadow.params.w > 0.5);
#ifdef NO_ARRAY_TEXTURES_SUPPORT
    return textureSampleCompare(
        view_bindings::spot_shadow_textures,
        view_bindings::directional_shadow_textures_comparison_sampler,
        layer_uv,
        reference,
    );
#else
    return textureSampleCompareLevel(
        view_bindings::spot_shadow_textures,
        view_bindings::directional_shadow_textures_comparison_sampler,
        layer_uv,
        i32(shadow.params.z),
        reference,
    );
#endif
}
