// Noise Reduction node, version 1. CPU reference: `maths::NoiseNode`.
//
// Luminance: a bilateral filter on sqrt(luminance) (where noise is about even), over a 7 × 7
// grid `spacing` apart: near and similar pixels count; Detail keeps more edges. Colour: the
// colour ratios (colour over luminance) move towards those of a blur (about 0.2% of the short
// side), where its luminance is similar, so colours don't bleed across edges.

struct Params {
    lum: f32,
    // Range sigma (sqrt luminance), spatial sigma and tap spacing (pixels of this image).
    sigma_r: f32,
    sigma_s: f32,
    spacing: f32,
    colour: f32,
    colour_level: f32,
}

@group(0) @binding(2) var<uniform> params: Params;

const EPS: f32 = 1e-5;
const MIN_SIGMA: f32 = 0.4;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    var c = px.rgb;
    let y0 = luma(c);
    var y = y0;
    if (params.lum > 0.0 && params.sigma_s >= MIN_SIGMA && y0 > EPS) {
        let last = vec2<i32>(textureDimensions(src)) - 1;
        let s0 = sqrt(y0);
        var sum = 0.0;
        var total = 0.0;
        for (var j = -3; j <= 3; j++) {
            let dy = floor(f32(j) * params.spacing + 0.5);
            for (var i = -3; i <= 3; i++) {
                let dx = floor(f32(i) * params.spacing + 0.5);
                let q = clamp(vec2<i32>(id.xy) + vec2<i32>(i32(dx), i32(dy)), vec2<i32>(0), last);
                let s = sqrt(max(luma(textureLoad(src, q, 0).rgb), 0.0));
                let ds = s - s0;
                let w = exp(-(dx * dx + dy * dy) / (2.0 * params.sigma_s * params.sigma_s)
                    - ds * ds / (2.0 * params.sigma_r * params.sigma_r));
                sum += w * s;
                total += w;
            }
        }
        let s1 = sum / total;
        y = s1 * s1;
        c = c * (y / y0);
    }
    if (params.colour > 0.0 && y > EPS) {
        let b = coarse(u32(params.colour_level), vec2<f32>(id.xy) + 0.5).rgb;
        let yb = luma(b);
        if (yb > EPS) {
            let edge = log2(y / yb);
            let w = params.colour * exp(-edge * edge / (2.0 * 0.25));
            c = y * mix(c / y, b / yb, w);
        }
    }
    finish(id.xy, px, c);
}
