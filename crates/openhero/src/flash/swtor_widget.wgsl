// Shapes for SWTOR-style Bevy widgets that borders and gradients cannot draw.
// `params.x` is the mode:
//   0: Notched card (cut bottom-right corner, even outline)
//   1: Selection sweep behind a list row
//   2: Empty item slot (dark well, rim, corner brackets)
//   3: Amber checkbox (`params.y` is 1 when checked)
//   4: Round amber slider thumb
#import bevy_ui::ui_vertex_output::UiVertexOutput

@group(1) @binding(0) var<uniform> color: vec4<f32>;
@group(1) @binding(1) var<uniform> border_color: vec4<f32>;
@group(1) @binding(2) var<uniform> params: vec4<f32>;

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let mode = i32(round(params.x));

    if mode == 0 {
        // Notched card. Measured in pixels, so the outline is even on a wide row.
        let px = in.uv * in.size;
        let d_rect = min(min(px.x, in.size.x - px.x), min(px.y, in.size.y - px.y));
        let far = in.size - px;
        let d_cut = (far.x + far.y - in.size.y * 0.28) / 1.4142136;
        let d_in = min(d_rect, d_cut);
        let line = max(in.size.y / 50.0, 1.0);
        let outline = 1.0 - smoothstep(line - 0.5, line + 0.5, d_in);
        let inside = smoothstep(-0.5, 0.5, d_in);
        return vec4<f32>(
            mix(color.rgb, border_color.rgb, outline),
            mix(color.a, border_color.a, outline) * inside,
        );
    } else if mode == 1 {
        // Selection sweep: a soft cyan band, dim enough to read text over.
        let dy = in.uv.y - 0.5;
        let band = exp(-dy * dy * 10.5);
        let hx = (in.uv.x - 0.34) / select(0.46, 0.24, in.uv.x < 0.34);
        let fade = exp(-hx * hx * 2.4)
            * smoothstep(0.0, 0.06, in.uv.x)
            * (1.0 - smoothstep(0.86, 1.0, in.uv.x));
        return vec4<f32>(color.rgb, color.a * band * fade * 0.35);
    } else if mode == 2 {
        let p = abs(in.uv - vec2<f32>(0.5, 0.5));
        let outer_d = max(p.x, p.y);
        let outer_rim = smoothstep(0.465, 0.490, outer_d);
        let arm_h = (1.0 - smoothstep(0.008, 0.018, abs(p.y - 0.24)))
            * smoothstep(0.14, 0.155, p.x)
            * (1.0 - smoothstep(0.245, 0.26, p.x));
        let arm_v = (1.0 - smoothstep(0.008, 0.018, abs(p.x - 0.24)))
            * smoothstep(0.14, 0.155, p.y)
            * (1.0 - smoothstep(0.245, 0.26, p.y));
        let diag_tick = (1.0 - smoothstep(0.007, 0.016, abs(p.x - p.y)))
            * smoothstep(0.30, 0.315, p.x)
            * (1.0 - smoothstep(0.37, 0.385, p.x));
        let reticle = clamp(max(max(arm_h, arm_v), diag_tick), 0.0, 1.0);
        let line_mix = clamp(max(outer_rim * 0.90, reticle * 0.48), 0.0, 1.0);
        let rgb = mix(color.rgb, border_color.rgb, line_mix);
        let alpha = mix(color.a, border_color.a, line_mix);
        return vec4<f32>(rgb, alpha);
    } else if mode == 3 {
        let p = abs(in.uv - vec2<f32>(0.5, 0.5));
        let edge = max(p.x, p.y);
        let frame_rim = smoothstep(0.42, 0.46, edge);
        let well_rgb = vec3<f32>(0.008, 0.018, 0.036);
        var rgb = mix(well_rgb, border_color.rgb, frame_rim);
        var alpha = mix(0.92, border_color.a, frame_rim);
        if params.y > 0.5 {
            let inner_mask = 1.0 - smoothstep(0.335, 0.365, edge);
            let ty = clamp((in.uv.y - 0.15) / 0.70, 0.0, 1.0);
            let top_spec = 1.0 - smoothstep(0.0, 0.18, ty);
            let bevel_shade = mix(1.06, 0.56, ty);
            let spec_col = vec3<f32>(1.0, 0.94, 0.72);
            let amber_rgb = mix(color.rgb * bevel_shade, spec_col, top_spec * 0.65);
            rgb = mix(rgb, amber_rgb, inner_mask);
            alpha = mix(alpha, max(color.a, 0.96), inner_mask);
        }
        return vec4<f32>(rgb, alpha);
    } else if mode == 4 {
        let r = length(in.uv - vec2<f32>(0.5, 0.5)) * 2.0;
        let halo = exp(-r * r * 3.6) * (1.0 - smoothstep(0.84, 1.0, r));
        let dark_rim = smoothstep(0.56, 0.64, r) * (1.0 - smoothstep(0.75, 0.84, r));
        let amber_ring = smoothstep(0.30, 0.40, r) * (1.0 - smoothstep(0.58, 0.66, r));
        let center_dot = 1.0 - smoothstep(0.22, 0.34, r);
        var rgb = color.rgb * (halo * 0.55 + amber_ring);
        rgb = mix(rgb, vec3<f32>(0.02, 0.02, 0.03), dark_rim * 0.9);
        rgb = mix(rgb, border_color.rgb, center_dot);
        let alpha = clamp(
            halo * 0.68 + dark_rim * 0.95 + amber_ring + center_dot,
            0.0,
            1.0,
        );
        return vec4<f32>(rgb, alpha);
    }

    return color;
}
