// Vibrance node, version 1. CPU reference: `maths::Vibrance`.
//
// Scales each colour's difference from grey of the same luminance: Saturation evenly,
// Vibrance most where colours are muted (by (1 − HSV saturation)²).

struct Params {
    vibrance: f32,
    saturation: f32,
    _a: f32,
    _b: f32,
}

@group(0) @binding(2) var<uniform> params: Params;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    let c = px.rgb;
    let y = luma(c);
    let hi = max(c.r, max(c.g, c.b));
    let lo = min(c.r, min(c.g, c.b));
    let s = clamp((hi - lo) / max(hi, 1e-6), 0.0, 1.0);
    let f = max((1.0 + params.vibrance * (1.0 - s) * (1.0 - s)) * (1.0 + params.saturation), 0.0);
    finish(id.xy, px, vec3<f32>(y) + (c - vec3<f32>(y)) * f);
}
