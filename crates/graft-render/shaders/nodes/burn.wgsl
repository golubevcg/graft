// Burn sky node, version 1. CPU reference: `maths::Burn`.
//
// Up to 1.5 stops darker through a built-in gradient: from the top (the sky), from the bottom,
// or towards the corners. Reach is how far it comes in; Feather how soft its edge is.

struct Params {
    stops: f32,
    // 0 from the top, 1 from the bottom, 2 vignette.
    shape: f32,
    reach: f32,
    feather: f32,
}

@group(0) @binding(2) var<uniform> params: Params;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    let s = vec2<f32>(size);
    let t = (f32(id.y) + 0.5) / s.y;
    let f = params.feather * 0.5;
    var w = 0.0;
    if (params.shape < 0.5) {
        w = 1.0 - smoothstep(params.reach - f, params.reach + f, t);
    } else if (params.shape < 1.5) {
        w = 1.0 - smoothstep(params.reach - f, params.reach + f, 1.0 - t);
    } else {
        let u = ((f32(id.x) + 0.5) / s.x - 0.5) * 2.0;
        let v = (t - 0.5) * 2.0;
        let d = length(vec2<f32>(u, v)) / sqrt(2.0);
        w = smoothstep(1.0 - params.reach - f, 1.0 - params.reach + f, d);
    }
    finish(id.xy, px, px.rgb * exp2(params.stops * w));
}
