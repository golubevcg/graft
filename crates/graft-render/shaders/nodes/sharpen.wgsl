// Sharpen node, version 1. CPU reference: `maths::Sharpen`.
//
// Unsharp masking of luminance, in stops: the pixel's luminance against a Gaussian blur of it
// (sigma pixels, sampled on a 7 × 7 grid `spacing` apart), at most a stop either way, times
// Amount. Masking limits it to edges (by the local gradient of log luminance).

struct Params {
    amount: f32,
    sigma: f32,
    spacing: f32,
    masking: f32,
}

@group(0) @binding(2) var<uniform> params: Params;

const MIN_SIGMA: f32 = 0.3;
const EPS: f32 = 1e-4;

fn lum_at(p: vec2<i32>) -> f32 {
    let last = vec2<i32>(textureDimensions(src)) - 1;
    return luma(textureLoad(src, clamp(p, vec2<i32>(0), last), 0).rgb);
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    if (params.amount == 0.0 || params.sigma < MIN_SIGMA) {
        finish(id.xy, px, px.rgb);
        return;
    }
    let c = vec2<i32>(id.xy);
    var sum = 0.0;
    var total = 0.0;
    for (var j = -3; j <= 3; j++) {
        let dy = floor(f32(j) * params.spacing + 0.5);
        for (var i = -3; i <= 3; i++) {
            let dx = floor(f32(i) * params.spacing + 0.5);
            let w = exp(-(dx * dx + dy * dy) / (2.0 * params.sigma * params.sigma));
            sum += w * lum_at(c + vec2<i32>(i32(dx), i32(dy)));
            total += w;
        }
    }
    let blurred = sum / total;
    let l = luma(px.rgb);
    let r = clamp(log2((l + EPS) / (blurred + EPS)), -1.0, 1.0);
    let g = abs(log2((lum_at(c + vec2<i32>(1, 0)) + EPS) / (lum_at(c - vec2<i32>(1, 0)) + EPS)))
        + abs(log2((lum_at(c + vec2<i32>(0, 1)) + EPS) / (lum_at(c - vec2<i32>(0, 1)) + EPS)));
    let m = 1.0 + (smoothstep(0.05, 0.35, g) - 1.0) * params.masking;
    finish(id.xy, px, px.rgb * exp2(params.amount * r * m));
}
