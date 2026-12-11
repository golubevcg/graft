// Contrast node, version 1. CPU reference: `maths::Contrast`.
//
// Works on luminance in stops around middle grey (l = log2(Y / 0.18)), then scales RGB by the
// luminance ratio, so hue and saturation ratios are kept.
//
// - Contrast sets the slope at middle grey to 2^(contrast/100 · 0.7). "Linear" applies it at
//   every tone (a pure power curve around grey, unbounded). "Film" and "Soft" fade the change out
//   towards the extremes with a tanh of radius 2.5 and 1.25 stops, an S-curve that compresses
//   highlights and shadows instead of clipping them.
// - Shadows / Highlights add up to ±1 stop, weighted from 0 at grey to 1 at 5 stops below /
//   2.5 stops above. Both stay monotonic over the full slider range.

struct Params {
    // Slope at middle grey minus one.
    slope_minus_one: f32,
    // Shoulder radius in stops; 0 = Linear.
    radius: f32,
    // In stops.
    shadows: f32,
    highlights: f32,
}

@group(0) @binding(2) var<uniform> params: Params;

const SHADOW_SPAN: f32 = 5.0;
const HIGHLIGHT_SPAN: f32 = 2.5;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    let y = luma(px.rgb);
    // Black, negative and NaN luminance pass through unchanged.
    if (!(y > 1e-6)) {
        textureStore(dst, id.xy, px);
        return;
    }
    let l = log2(y / GREY);
    var g = l;
    if (params.radius > 0.0) {
        // Clamped: some drivers' tanh overflows to NaN for large arguments.
        g = params.radius * tanh(clamp(l / params.radius, -10.0, 10.0));
    }
    let l1 = l + params.slope_minus_one * g;
    let ws = 1.0 - smoothstep(-SHADOW_SPAN, 0.0, l1);
    let wh = smoothstep(0.0, HIGHLIGHT_SPAN, l1);
    let l2 = l1 + params.shadows * ws + params.highlights * wh;
    finish(id.xy, px, px.rgb * exp2(l2 - l));
}
