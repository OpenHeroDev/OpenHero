// AMD FidelityFX Super Resolution 1.0, edge-adaptive spatial upsampling
// (EASU). A WGSL port of `FsrEasuF` and its helpers from AMD's
// `ffx_fsr1.h`, version 1.0.2:
//
// Copyright (c) 2021 Advanced Micro Devices, Inc. All rights reserved.
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.
//
// The main pass drew its picture into the top left `main_pass_viewport.zw`
// pixels of `source`, which is the full size of the view. This pass writes
// every pixel of the full-size `viewport.zw` output. The 12 taps are read
// with `textureLoad` and clamped to the drawn corner, so the stale pixels
// outside it are never read.
//
// The SWTOR shaders write display-ready sRGB values, so the input is
// already in the perceptual space EASU expects and needs no conversion.

#import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput
#import bevy_render::view::View

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var<uniform> view: View;

// The alpha of one tap. It is the pixel's bloom amount, and the bloom pass runs
// after this one.
fn tap_alpha(base: vec2<i32>, offset: vec2<i32>, first: vec2<i32>, last: vec2<i32>) -> f32 {
    return textureLoad(source, clamp(base + offset, first, last), 0).a;
}

// One tap of the input, clamped to the drawn corner.
fn tap(base: vec2<i32>, offset: vec2<i32>, first: vec2<i32>, last: vec2<i32>) -> vec3<f32> {
    return textureLoad(source, clamp(base + offset, first, last), 0).rgb;
}

// Luma times 2, as EASU's direction analysis uses it.
fn luma2(c: vec3<f32>) -> f32 {
    return c.b * 0.5 + (c.r * 0.5 + c.g);
}

// Accumulates direction and length for one of the four bilinear corners
// (`FsrEasuSetF`). The taps form a cross:
//     a
//   b c d
//     e
fn easu_set(
    dir: ptr<function, vec2<f32>>,
    len: ptr<function, f32>,
    w: f32,
    la: f32,
    lb: f32,
    lc: f32,
    ld: f32,
    le: f32,
) {
    let dc = ld - lc;
    let cb = lc - lb;
    var len_x = max(abs(dc), abs(cb));
    len_x = 1.0 / max(len_x, 1.0e-20);
    let dir_x = ld - lb;
    len_x = clamp(abs(dir_x) * len_x, 0.0, 1.0);
    len_x = len_x * len_x;

    let ec = le - lc;
    let ca = lc - la;
    var len_y = max(abs(ec), abs(ca));
    len_y = 1.0 / max(len_y, 1.0e-20);
    let dir_y = le - la;
    len_y = clamp(abs(dir_y) * len_y, 0.0, 1.0);
    len_y = len_y * len_y;

    *dir += vec2<f32>(dir_x, dir_y) * w;
    *len += (len_x + len_y) * w;
}

// Adds one filtered tap (`FsrEasuTapF`): the offset is rotated into the
// edge's direction, scaled anisotropically, and weighted by the windowed
// approximation of the Lanczos-2 kernel.
fn easu_tap(
    acc_c: ptr<function, vec3<f32>>,
    acc_w: ptr<function, f32>,
    off: vec2<f32>,
    dir: vec2<f32>,
    len: vec2<f32>,
    lob: f32,
    clp: f32,
    c: vec3<f32>,
) {
    var v = vec2<f32>(off.x * dir.x + off.y * dir.y, off.x * (-dir.y) + off.y * dir.x);
    v = v * len;
    let d2 = min(v.x * v.x + v.y * v.y, clp);
    var wb = (2.0 / 5.0) * d2 - 1.0;
    var wa = lob * d2 - 1.0;
    wb = wb * wb;
    wa = wa * wa;
    wb = (25.0 / 16.0) * wb - (25.0 / 16.0 - 1.0);
    let w = wb * wa;
    *acc_c += c * w;
    *acc_w += w;
}

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let input_size = max(view.main_pass_viewport.zw, vec2<f32>(1.0));
    let output_size = max(view.viewport.zw, vec2<f32>(1.0));
    // The drawn corner starts at the viewport's origin.
    let first = vec2<i32>(view.viewport.xy);
    let last = first + vec2<i32>(input_size) - vec2<i32>(1);

    // The output pixel's position in input pixels, where whole numbers are
    // input pixel centres (`con0` in the reference).
    let ip = floor(in.position.xy - view.viewport.xy);
    let scale = input_size / output_size;
    var pp = ip * scale + (0.5 * scale - 0.5);
    let fp = floor(pp);
    pp = pp - fp;
    let base = first + vec2<i32>(fp);

    // The 12-tap pattern around `f`, the input pixel at or left of and
    // above the sample point:
    //       b c
    //     e f g h
    //     i j k l
    //       n o
    let b = tap(base, vec2<i32>(0, -1), first, last);
    let c = tap(base, vec2<i32>(1, -1), first, last);
    let e = tap(base, vec2<i32>(-1, 0), first, last);
    let f = tap(base, vec2<i32>(0, 0), first, last);
    let g = tap(base, vec2<i32>(1, 0), first, last);
    let h = tap(base, vec2<i32>(2, 0), first, last);
    let i = tap(base, vec2<i32>(-1, 1), first, last);
    let j = tap(base, vec2<i32>(0, 1), first, last);
    let k = tap(base, vec2<i32>(1, 1), first, last);
    let l = tap(base, vec2<i32>(2, 1), first, last);
    let n = tap(base, vec2<i32>(0, 2), first, last);
    let o = tap(base, vec2<i32>(1, 2), first, last);

    let bl = luma2(b);
    let cl = luma2(c);
    let el = luma2(e);
    let fl = luma2(f);
    let gl = luma2(g);
    let hl = luma2(h);
    let il = luma2(i);
    let jl = luma2(j);
    let kl = luma2(k);
    let ll = luma2(l);
    let nl = luma2(n);
    let ol = luma2(o);

    // Direction and length from the four bilinear corners f, g, j and k.
    var dir = vec2<f32>(0.0);
    var len = 0.0;
    easu_set(&dir, &len, (1.0 - pp.x) * (1.0 - pp.y), bl, el, fl, gl, jl);
    easu_set(&dir, &len, pp.x * (1.0 - pp.y), cl, fl, gl, hl, kl);
    easu_set(&dir, &len, (1.0 - pp.x) * pp.y, fl, il, jl, kl, nl);
    easu_set(&dir, &len, pp.x * pp.y, gl, jl, kl, ll, ol);

    // Normalise the direction, falling back to (1, 0) when it is too short.
    let dir2 = dir * dir;
    var dir_r = dir2.x + dir2.y;
    let zero = dir_r < (1.0 / 32768.0);
    dir_r = select(inverseSqrt(max(dir_r, 1.0e-20)), 1.0, zero);
    dir.x = select(dir.x, 1.0, zero);
    dir = dir * dir_r;

    // Shape the length: 0 for no edge, 1 for a strong edge.
    len = len * 0.5;
    len = len * len;
    // Stretch the kernel along an axis-aligned edge less than a diagonal one.
    let stretch = (dir.x * dir.x + dir.y * dir.y) / max(max(abs(dir.x), abs(dir.y)), 1.0e-20);
    let len2 = vec2<f32>(1.0 + (stretch - 1.0) * len, 1.0 - 0.5 * len);
    // The negative lobe's strength, and the clipping point of the window.
    let lob = 0.5 + ((1.0 / 4.0 - 0.04) - 0.5) * len;
    let clp = 1.0 / lob;

    // Deringing limits from the four nearest taps.
    let min4 = min(min(f, g), min(j, k));
    let max4 = max(max(f, g), max(j, k));

    var acc_c = vec3<f32>(0.0);
    var acc_w = 0.0;
    easu_tap(&acc_c, &acc_w, vec2<f32>(0.0, -1.0) - pp, dir, len2, lob, clp, b);
    easu_tap(&acc_c, &acc_w, vec2<f32>(1.0, -1.0) - pp, dir, len2, lob, clp, c);
    easu_tap(&acc_c, &acc_w, vec2<f32>(-1.0, 1.0) - pp, dir, len2, lob, clp, i);
    easu_tap(&acc_c, &acc_w, vec2<f32>(0.0, 1.0) - pp, dir, len2, lob, clp, j);
    easu_tap(&acc_c, &acc_w, vec2<f32>(0.0, 0.0) - pp, dir, len2, lob, clp, f);
    easu_tap(&acc_c, &acc_w, vec2<f32>(-1.0, 0.0) - pp, dir, len2, lob, clp, e);
    easu_tap(&acc_c, &acc_w, vec2<f32>(1.0, 1.0) - pp, dir, len2, lob, clp, k);
    easu_tap(&acc_c, &acc_w, vec2<f32>(2.0, 1.0) - pp, dir, len2, lob, clp, l);
    easu_tap(&acc_c, &acc_w, vec2<f32>(2.0, 0.0) - pp, dir, len2, lob, clp, h);
    easu_tap(&acc_c, &acc_w, vec2<f32>(1.0, 0.0) - pp, dir, len2, lob, clp, g);
    easu_tap(&acc_c, &acc_w, vec2<f32>(1.0, 2.0) - pp, dir, len2, lob, clp, o);
    easu_tap(&acc_c, &acc_w, vec2<f32>(0.0, 2.0) - pp, dir, len2, lob, clp, n);

    let color = min(max4, max(min4, acc_c / max(acc_w, 1.0e-20)));
    // The bloom amount needs no sharp edges, so four taps are blended.
    let alpha = mix(
        mix(
            tap_alpha(base, vec2<i32>(0, 0), first, last),
            tap_alpha(base, vec2<i32>(1, 0), first, last),
            pp.x,
        ),
        mix(
            tap_alpha(base, vec2<i32>(0, 1), first, last),
            tap_alpha(base, vec2<i32>(1, 1), first, last),
            pp.x,
        ),
        pp.y,
    );
    return vec4<f32>(color, alpha);
}
