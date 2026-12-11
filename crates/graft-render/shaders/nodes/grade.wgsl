// Grade node, version 1. CPU reference: `maths::Grade`.
//
// Nuke's Grade, per channel: a·v + b, where a = multiply·(gain − lift) / (whitepoint −
// blackpoint) and b = offset + lift − a·blackpoint (both worked out on the CPU); then
// v^(1/gamma) for positive values; then the black and white clamps.

struct Params {
    a: f32,
    b: f32,
    inv_gamma: f32,
    black_clamp: f32,
    white_clamp: f32,
    _pad: vec3<f32>,
}

@group(0) @binding(2) var<uniform> params: Params;

fn grade(v: f32) -> f32 {
    var out = params.a * v + params.b;
    if (params.inv_gamma != 1.0 && out > 0.0) {
        out = pow(out, params.inv_gamma);
    }
    if (params.black_clamp > 0.5) {
        out = max(out, 0.0);
    }
    if (params.white_clamp > 0.5) {
        out = min(out, 1.0);
    }
    return out;
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    finish(id.xy, px, vec3<f32>(grade(px.r), grade(px.g), grade(px.b)));
}
