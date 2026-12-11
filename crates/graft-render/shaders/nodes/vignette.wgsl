// Vignette node, version 1. CPU reference: `maths::Vignette`.
//
// Up to ±2 stops, rising from `start` to `start + width` in distance from the centre (1 at
// the edges' midpoints). Roundness bends the shape from the image's ellipse towards a
// rectangle (−) or a circle (+). Highlights spares bright areas when darkening.

struct Params {
    stops: f32,
    start: f32,
    width: f32,
    round: f32,
    highlights: f32,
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
    var uv = ((vec2<f32>(id.xy) + 0.5) / s - 0.5) * 2.0;
    if (params.round > 0.0) {
        let aspect = s.x / s.y;
        if (aspect > 1.0) {
            uv.x *= 1.0 + (aspect - 1.0) * params.round;
        } else {
            uv.y *= 1.0 + (1.0 / aspect - 1.0) * params.round;
        }
    }
    let n = 2.0 + 6.0 * max(-params.round, 0.0);
    let d = pow(pow(abs(uv.x), n) + pow(abs(uv.y), n), 1.0 / n);
    let v = smoothstep(params.start, params.start + params.width, d);
    var k = 1.0;
    if (params.stops < 0.0) {
        let l = max(luma(px.rgb), 1e-6);
        k = 1.0 - params.highlights * smoothstep(0.0, 2.0, log2(l / GREY));
    }
    finish(id.xy, px, px.rgb * exp2(params.stops * v * k));
}
