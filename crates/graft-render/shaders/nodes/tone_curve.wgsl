// Tone Curve node, version 1. CPU reference: `maths::ToneCurveNode`.
//
// The curve acts on brightness as the screen shows it (luminance^(1/2.2), 0..1), sampled at 33
// knots and interpolated between them; above 1 it carries on at its end slope. Colours keep
// their hue: the pixel is scaled by the change in luminance.

struct Params {
    // 33 knots, 4 per vec4.
    knots: array<vec4<f32>, 9>,
    slope: f32,
}

@group(0) @binding(2) var<uniform> params: Params;

fn knot(i: u32) -> f32 {
    return params.knots[i / 4u][i % 4u];
}

fn curve(x: f32) -> f32 {
    if (x >= 1.0) {
        return knot(32u) + (x - 1.0) * params.slope;
    }
    let t = max(x, 0.0) * 32.0;
    let i = min(u32(t), 31u);
    return mix(knot(i), knot(i + 1u), t - f32(i));
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    let y = luma(px.rgb);
    if (!(y > 0.0)) {
        finish(id.xy, px, px.rgb);
        return;
    }
    let l = pow(y, 1.0 / 2.2);
    let y2 = pow(max(curve(l), 0.0), 2.2);
    finish(id.xy, px, px.rgb * (y2 / y));
}
