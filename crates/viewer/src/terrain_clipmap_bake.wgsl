// Compute shader that bakes splatted terrain diffuse, normal, and gloss
// into toroidal GPU ClipMap array layers for a dirty (ring, rect, tile) region.
//
// Preserves the exact height-biased luma blending from `terrain_splat.wgsl`.

struct ClipMapBakeUniform {
    layer: array<vec4<i32>, 4>,
    scale: array<vec4<f32>, 4>,
    weights_size: vec4<f32>,
    // xy = tile world min XZ (m), zw = tile inverse world size XZ (1/m)
    tile_bounds: vec4<f32>,
    // xy = dirty rect origin in world texels, zw = dirty rect size in texels
    dirty_rect: vec4<i32>,
    // x = ring index (0..3), y = texel size in metres, z = clipmap size (1024), w = flags
    ring_info: vec4<f32>,
}

@group(0) @binding(0) var<uniform> bake: ClipMapBakeUniform;
@group(0) @binding(1) var layer_texture: texture_2d_array<f32>;
@group(0) @binding(2) var layer_sampler: sampler;
@group(0) @binding(3) var weight_texture: texture_2d_array<f32>;
@group(0) @binding(4) var weight_sampler: sampler;
@group(0) @binding(5) var gloss_layers: texture_2d_array<f32>;
@group(0) @binding(6) var gloss_sampler: sampler;
@group(0) @binding(7) var normal_layers: texture_2d_array<f32>;
@group(0) @binding(8) var normal_sampler: sampler;
@group(0) @binding(9) var clip_diffuse: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(10) var clip_normal: texture_storage_2d_array<rgba8unorm, write>;
@group(0) @binding(11) var clip_gloss: texture_storage_2d_array<rgba8unorm, write>;

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let lx = i32(gid.x);
    let ly = i32(gid.y);
    if lx >= bake.dirty_rect.z || ly >= bake.dirty_rect.w {
        return;
    }

    let world_tx = bake.dirty_rect.x + lx;
    let world_tz = bake.dirty_rect.y + ly;
    let texel_m = bake.ring_info.y;
    let world_xz = vec2<f32>(
        (f32(world_tx) + 0.5) * texel_m,
        (f32(world_tz) + 0.5) * texel_m,
    );

    let tile_uv = (world_xz - bake.tile_bounds.xy) * bake.tile_bounds.zw;
    if tile_uv.x < 0.0 || tile_uv.x > 1.0 || tile_uv.y < 0.0 || tile_uv.y > 1.0 {
        return;
    }

    let size = bake.weights_size.xy;
    let wuv = (tile_uv * (size - vec2<f32>(1.0)) + vec2<f32>(0.5)) / size;
    let slots = i32(bake.weights_size.z);
    let flags = u32(bake.weights_size.w + 0.5);
    let has_gloss = (flags & 1u) != 0u;
    let has_normal = (flags & 2u) != 0u;
    let normal_dxt5nm = (flags & 4u) != 0u;

    // Analytic mip derivatives matching world texel footprint.
    let dx_world = vec2<f32>(texel_m, 0.0);
    let dy_world = vec2<f32>(0.0, texel_m);

    var albedo = vec3<f32>(0.0);
    var total = 0.0;
    var gloss_accum = vec4<f32>(0.0);
    var gloss_total = 0.0;
    var normal_xy_accum = vec2<f32>(0.0);
    var normal_total = 0.0;

    for (var g = 0; g < 4; g = g + 1) {
        if g * 4 >= slots {
            break;
        }
        let w = textureSampleLevel(weight_texture, weight_sampler, wuv, g, 0.0);
        let ids = bake.layer[g];
        let sc = bake.scale[g];
        for (var c = 0; c < 4; c = c + 1) {
            let layer = ids[c];
            let weight = w[c];
            if layer < 0 || weight <= 0.001 {
                continue;
            }
            let s = sc[c];
            let uv_layer = world_xz * s;
            let dx_layer = dx_world * s;
            let dy_layer = dy_world * s;
            let colour = textureSampleGrad(layer_texture, layer_sampler, uv_layer, layer, dx_layer, dy_layer).rgb;
            let luma = dot(colour, vec3<f32>(0.299, 0.587, 0.114));
            let h_weight = max(weight + (luma - 0.5) * 0.28 * weight * (1.0 - weight), 0.0001);
            albedo = albedo + colour * h_weight;
            total = total + h_weight;

            if weight > 0.05 {
                if has_gloss {
                    let gs = textureSampleGrad(gloss_layers, gloss_sampler, uv_layer, layer, dx_layer, dy_layer);
                    gloss_accum = gloss_accum + gs * h_weight;
                    gloss_total = gloss_total + h_weight;
                }
                if has_normal {
                    let ns = textureSampleGrad(normal_layers, normal_sampler, uv_layer, layer, dx_layer, dy_layer);
                    let nxy = select(
                        vec2<f32>(ns.r * 2.0 - 1.0, ns.g * 2.0 - 1.0),
                        vec2<f32>(ns.a * 2.0 - 1.0, -(ns.g * 2.0 - 1.0)),
                        normal_dxt5nm,
                    );
                    normal_xy_accum = normal_xy_accum + nxy * h_weight;
                    normal_total = normal_total + h_weight;
                }
            }
        }
    }

    let clip_sz = i32(bake.ring_info.z + 0.5);
    let ring = i32(bake.ring_info.x + 0.5);
    let tx = ((world_tx % clip_sz) + clip_sz) % clip_sz;
    let ty = ((world_tz % clip_sz) + clip_sz) % clip_sz;
    let coord = vec2<i32>(tx, ty);

    // The clipmap wraps around, so this texel can still hold the ground of an
    // older camera position. A texel without any layer is cleared, and its zero
    // alpha sends the terrain shader back to the full splat blend.
    if total <= 0.001 {
        textureStore(clip_diffuse, coord, ring, vec4<f32>(0.0));
        textureStore(clip_normal, coord, ring, vec4<f32>(0.5, 0.5, 0.0, 0.0));
        textureStore(clip_gloss, coord, ring, vec4<f32>(0.0));
        return;
    }

    albedo = albedo / total;

    textureStore(clip_diffuse, coord, ring, vec4<f32>(albedo, 1.0));

    if normal_total > 0.001 {
        let nxy = clamp(normal_xy_accum / normal_total, vec2<f32>(-1.0), vec2<f32>(1.0));
        textureStore(clip_normal, coord, ring, vec4<f32>(nxy * 0.5 + 0.5, 0.0, 1.0));
    } else {
        textureStore(clip_normal, coord, ring, vec4<f32>(0.5, 0.5, 0.0, 0.0));
    }

    if gloss_total > 0.001 {
        textureStore(clip_gloss, coord, ring, gloss_accum / gloss_total);
    } else {
        textureStore(clip_gloss, coord, ring, vec4<f32>(0.0));
    }
}

struct DownsampleUniform {
    // x = ring, y = dst_x0, z = dst_y0, w = dst_w
    dst_info: vec4<i32>,
    // x = dst_h, y = dst_size, z = src_size, w = 0
    size_info: vec4<i32>,
}

@group(0) @binding(12) var<uniform> ds_uni: DownsampleUniform;
@group(0) @binding(13) var ds_src_diffuse: texture_2d_array<f32>;
@group(0) @binding(14) var ds_src_normal: texture_2d_array<f32>;
@group(0) @binding(15) var ds_src_gloss: texture_2d_array<f32>;
@group(0) @binding(16) var ds_dst_diffuse: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(17) var ds_dst_normal: texture_storage_2d_array<rgba8unorm, write>;
@group(0) @binding(18) var ds_dst_gloss: texture_storage_2d_array<rgba8unorm, write>;

@compute @workgroup_size(8, 8, 1)
fn downsample_mip(@builtin(global_invocation_id) gid: vec3<u32>) {
    let lx = i32(gid.x);
    let ly = i32(gid.y);
    if lx >= ds_uni.dst_info.w || ly >= ds_uni.size_info.x {
        return;
    }
    let ring = ds_uni.dst_info.x;
    let dst_sz = ds_uni.size_info.y;
    let src_sz = ds_uni.size_info.z;

    let wx = ds_uni.dst_info.y + lx;
    let wy = ds_uni.dst_info.z + ly;
    let dx = ((wx % dst_sz) + dst_sz) % dst_sz;
    let dy = ((wy % dst_sz) + dst_sz) % dst_sz;

    let sx0 = (dx * 2) % src_sz;
    let sx1 = (dx * 2 + 1) % src_sz;
    let sy0 = (dy * 2) % src_sz;
    let sy1 = (dy * 2 + 1) % src_sz;

    let d00 = textureLoad(ds_src_diffuse, vec2<i32>(sx0, sy0), ring, 0);
    let d10 = textureLoad(ds_src_diffuse, vec2<i32>(sx1, sy0), ring, 0);
    let d01 = textureLoad(ds_src_diffuse, vec2<i32>(sx0, sy1), ring, 0);
    let d11 = textureLoad(ds_src_diffuse, vec2<i32>(sx1, sy1), ring, 0);
    let w_sum = d00.a + d10.a + d01.a + d11.a;
    let dst_coord = vec2<i32>(dx, dy);
    if w_sum > 0.001 {
        let rgb = (d00.rgb * d00.a + d10.rgb * d10.a + d01.rgb * d01.a + d11.rgb * d11.a) / w_sum;
        textureStore(ds_dst_diffuse, dst_coord, ring, vec4<f32>(rgb, w_sum * 0.25));
    } else {
        textureStore(ds_dst_diffuse, dst_coord, ring, vec4<f32>(0.0));
    }

    let n00 = textureLoad(ds_src_normal, vec2<i32>(sx0, sy0), ring, 0);
    let n10 = textureLoad(ds_src_normal, vec2<i32>(sx1, sy0), ring, 0);
    let n01 = textureLoad(ds_src_normal, vec2<i32>(sx0, sy1), ring, 0);
    let n11 = textureLoad(ds_src_normal, vec2<i32>(sx1, sy1), ring, 0);
    let nw = n00.a + n10.a + n01.a + n11.a;
    if nw > 0.001 {
        let n_avg = (n00.xy * n00.a + n10.xy * n10.a + n01.xy * n01.a + n11.xy * n11.a) / nw;
        textureStore(ds_dst_normal, dst_coord, ring, vec4<f32>(n_avg, 0.0, nw * 0.25));
    } else {
        textureStore(ds_dst_normal, dst_coord, ring, vec4<f32>(0.5, 0.5, 0.0, 0.0));
    }

    let g00 = textureLoad(ds_src_gloss, vec2<i32>(sx0, sy0), ring, 0);
    let g10 = textureLoad(ds_src_gloss, vec2<i32>(sx1, sy0), ring, 0);
    let g01 = textureLoad(ds_src_gloss, vec2<i32>(sx0, sy1), ring, 0);
    let g11 = textureLoad(ds_src_gloss, vec2<i32>(sx1, sy1), ring, 0);
    textureStore(ds_dst_gloss, dst_coord, ring, (g00 + g10 + g01 + g11) * 0.25);
}
