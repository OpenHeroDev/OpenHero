// A lightsaber blade drawn round, for OpenHero's Rounded Lightsaber Blades
// option.
//
// SWTOR draws each layer of a blade (its glow, its core) as a few flat planes
// that cross along it. From the side they pass for a beam, but from the tip
// they show as a star. This shader finds where each pixel's ray passes the
// blade and draws the same planes there, always turned evenly around the
// viewer, with the layer's own texture, colours and blending. Down the blade
// it goes over to a round end.

#import bevy_pbr::{
    pbr_types::{PbrInput, STANDARD_MATERIAL_FLAGS_FOG_ENABLED_BIT},
    mesh_view_bindings::view,
    pbr_functions::main_pass_post_lighting_processing,
    view_transformations::depth_ndc_to_view_z,
}

#ifdef DEPTH_PREPASS
#import bevy_pbr::prepass_utils::prepass_depth
#endif

struct SaberBladeUniform {
    // Colour in .xyz, brightness stop in .w.
    hue0: vec4<f32>,
    hue1: vec4<f32>,
    hue2: vec4<f32>,
    hue3: vec4<f32>,
    use_hue_ramp: u32,
    // 0 = alpha blend, 1 = (One, One), 2 = (SrcAlpha, One).
    is_additive: u32,
    bloom_gain: f32,
    // How close to a surface the blade starts to fade, in metres, and how
    // sharply.
    max_depth: f32,
    sharpness: f32,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(0) var<uniform> blade: SaberBladeUniform;
@group(#{MATERIAL_BIND_GROUP}) @binding(1) var blade_texture: texture_2d<f32>;
@group(#{MATERIAL_BIND_GROUP}) @binding(2) var blade_sampler: sampler;

struct Vertex {
    // The corners of a box around the blade, in the world.
    @location(0) position: vec3<f32>,
    // The lower end of the planes, and half their width.
    @location(1) base: vec4<f32>,
    // The upper end, and how many planes cross.
    @location(2) tip: vec4<f32>,
    // The texture at the lower left and the upper right corner.
    @location(3) uv: vec4<f32>,
    @location(4) colour: vec4<f32>,
}

struct Varying {
    @builtin(position) position: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) @interpolate(flat) base: vec4<f32>,
    @location(2) @interpolate(flat) tip: vec4<f32>,
    @location(3) @interpolate(flat) uv: vec4<f32>,
    @location(4) @interpolate(flat) colour: vec4<f32>,
}

struct Shaded {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
}

const PI: f32 = 3.14159265;
// The part of the planes' length that the textures draw solid.
const SOLID: vec2<f32> = vec2<f32>(0.12, 0.90);
// The sine of the angle between the view and the blade, where only the round
// end is drawn and where only the planes are.
const END_ON: vec2<f32> = vec2<f32>(0.2, 0.5);

@vertex
fn vertex(in: Vertex) -> Varying {
    var out: Varying;
    out.position = view.clip_from_world * vec4<f32>(in.position, 1.0);
    out.world = in.position;
    out.base = in.base;
    out.tip = in.tip;
    out.uv = in.uv;
    out.colour = in.colour;
    return out;
}

// The brightness of a linear colour as the game stores it. The game tests
// stored colours against 1/128, which is almost black. The same number on linear
// light is about a tenth of full brightness on the screen, and testing against
// it cuts the soft edge off a faint glow.
fn stored_luma(linear_rgb: vec3<f32>) -> f32 {
    let stored = pow(max(linear_rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    return dot(stored, vec3<f32>(0.299, 0.587, 0.114));
}

fn hue(rgb: vec3<f32>) -> vec3<f32> {
    let lum = rgb.r * 0.33 + rgb.g * 0.34 + rgb.b * 0.33;
    let t0 = clamp((lum - blade.hue0.w) / max(blade.hue1.w - blade.hue0.w, 0.0001), 0.0, 1.0);
    let t1 = clamp((lum - blade.hue1.w) / max(blade.hue2.w - blade.hue1.w, 0.0001), 0.0, 1.0);
    let t2 = clamp((lum - blade.hue2.w) / max(blade.hue3.w - blade.hue2.w, 0.0001), 0.0, 1.0);
    let low = mix(mix(blade.hue0.rgb, blade.hue1.rgb, t0), blade.hue2.rgb, t1);
    if blade.hue3.w > blade.hue2.w + 0.0001 {
        return mix(low, blade.hue3.rgb, t2);
    }
    return low;
}

// The layer's colour at a place on one plane. `at.x` goes from -1 to 1 across
// it and `at.y` from 0 to 1 up it. The colour is multiplied by its cover.
fn plane(at: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, uv: vec4<f32>, tint: vec4<f32>) -> vec4<f32> {
    if abs(at.x) >= 1.0 || at.y <= 0.0 || at.y >= 1.0 {
        return vec4<f32>(0.0);
    }
    let size = uv.zw - uv.xy;
    let coord = uv.xy + size * vec2<f32>(at.x * 0.5 + 0.5, at.y);
    let scale = size * vec2<f32>(0.5, 1.0);
    let texel = textureSampleGrad(blade_texture, blade_sampler, coord, dx * scale, dy * scale);
    var rgb = texel.rgb;
    if blade.use_hue_ramp != 0u {
        rgb = hue(rgb);
    }
    rgb *= tint.rgb;
    let a = texel.a * tint.a;
    if a < 0.0078125 || (blade.is_additive != 0u && stored_luma(rgb) < 0.0078125) {
        return vec4<f32>(0.0);
    }
    if blade.is_additive == 1u {
        return vec4<f32>(rgb, 0.0);
    }
    return vec4<f32>(rgb * a, select(a, 0.0, blade.is_additive == 2u));
}

@fragment
fn fragment(in: Varying) -> Shaded {
    let eye = view.world_position;
    let ray = normalize(in.world - eye);
    let long = distance(in.base.xyz, in.tip.xyz);
    let way = (in.tip.xyz - in.base.xyz) / long;
    let wide = in.base.w;
    let count = clamp(i32(in.tip.w + 0.5), 1, 12);

    // Where the ray passes the blade's middle line.
    let start = eye - in.base.xyz;
    let across = ray - way * dot(ray, way);
    let slant = length(across);
    let safe = max(slant, 0.0001);
    let ahead = across / safe;
    let flat_from = start - way * dot(start, way);
    let reach = -dot(flat_from, ahead) / safe;
    let up = dot(start + ray * reach, way);
    let off = dot(flat_from, cross(way, ahead));

    // The nearest place on the solid part of the blade, for its round end.
    let near_up = clamp(up, SOLID.x * long, SOLID.y * long);
    let near = in.base.xyz + way * near_up;
    let along_ray = max(dot(near - eye, ray), 0.0);
    let gap = eye + ray * along_ray - near;
    let round_at = vec2<f32>(length(gap) / wide, near_up / long);

    let side_at = vec2<f32>(off / wide, up / long);
    let side_dx = dpdx(side_at);
    let side_dy = dpdy(side_at);
    let round_dx = dpdx(round_at);
    let round_dy = dpdy(round_at);

    let planes = smoothstep(END_ON.x, END_ON.y, slant);
    let lean = dot(ray, way) / safe;
    var sum = vec4<f32>(0.0);
    // From the nearest plane to the furthest.
    for (var i = 0; i < count; i++) {
        let turn = ((f32(i) + 0.5) / f32(count) - 0.5) * PI * sign(off + 0.000001);
        let c = cos(turn);
        let s = sin(turn);
        var here = vec4<f32>(0.0);
        if planes > 0.0 {
            let rise = off * (s / c) * lean;
            let at = vec2<f32>(side_at.x / c, (up + rise) / long);
            here = plane(at, side_dx / c, side_dy / c, in.uv, in.colour) * planes;
        }
        if planes < 1.0 {
            let at = vec2<f32>(round_at.x / c, round_at.y);
            here += plane(at, round_dx / c, round_dy / c, in.uv, in.colour) * (1.0 - planes);
        }
        sum += here * (1.0 - sum.a);
    }
    if max(sum.a, max(sum.r, max(sum.g, sum.b))) < 0.002 {
        discard;
    }

    var out: Shaded;
    var color: vec4<f32>;
    if blade.is_additive != 0u {
        color = vec4<f32>(sum.rgb, 1.0);
    } else {
        color = vec4<f32>(sum.rgb / max(sum.a, 0.0001), sum.a);
    }
    color = vec4<f32>(color.rgb * max(blade.bloom_gain, 0.01), color.a);

    let hit = eye + ray * mix(along_ray, clamp(reach, 0.0, along_ray + wide * 4.0), planes);
    let clip = view.clip_from_world * vec4<f32>(hit, 1.0);
    out.depth = clamp(clip.z / max(clip.w, 0.0001), 0.0, 1.0);

    var pbr_input: PbrInput;
    pbr_input.material.flags = STANDARD_MATERIAL_FLAGS_FOG_ENABLED_BIT;
    pbr_input.world_position = vec4<f32>(hit, 1.0);
    pbr_input.frag_coord = in.position;
    let fogged = main_pass_post_lighting_processing(pbr_input, color);
    if blade.is_additive != 0u {
        out.color = mix(color, fogged, 0.75);
    } else {
        out.color = fogged;
    }

#ifdef DEPTH_PREPASS
    if blade.max_depth > 0.0001 {
        let behind = depth_ndc_to_view_z(prepass_depth(in.position, 0u));
        let here = depth_ndc_to_view_z(out.depth);
        let room = max(here - behind, 0.0);
        let near_fade = pow(clamp(room / blade.max_depth, 0.0, 1.0), max(blade.sharpness, 0.05));
        // From 150 m to 190 m away the fade goes, as on every soft particle.
        let fade = mix(near_fade, 1.0, clamp((abs(here) - 150.0) * 0.025, 0.0, 1.0));
        if blade.is_additive == 1u {
            out.color = out.color * fade;
        } else {
            out.color.a *= fade;
        }
    }
#endif
    return out;
}
