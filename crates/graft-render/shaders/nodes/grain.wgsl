// Grain node, version 1. CPU reference: `maths::Grain`.
//
// Monochrome film-like grain, applied in stops (multiplicative in linear light, like density
// noise in film), strongest in the midtones and fading towards black and white.
//
// The noise is value noise on a lattice whose cell is a fixed fraction of the image's short edge,
// so it is the same field at every resolution and the drag proxy shows the same grain as the
// full-resolution render. A second octave, twice as coarse, adds clumping (Roughness). Where a
// cell is smaller than a pixel (proxy, small images) the lattice is point-sampled and its
// amplitude reduced to what averaging over the pixel would leave.

struct Params {
    // Noise strength in stops (amount/100 · 0.5).
    stops: f32,
    // Cell size of the fine octave, in pixels of this image.
    cell: f32,
    // Weight of the coarse octave (0..0.6).
    rough: f32,
    seed: u32,
}

@group(0) @binding(2) var<uniform> params: Params;

const TONE_SPAN: f32 = 2.5;
// Smoothstep-interpolated value noise has ~0.743 of the lattice's standard deviation.
const NOISE_NORM: f32 = 1.346;

fn pcg(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

// Roughly normal (sum of four bytes), mean 0, standard deviation 1.
fn lattice(p: vec2<i32>, seed: u32) -> f32 {
    let h = pcg(bitcast<u32>(p.x) ^ pcg(bitcast<u32>(p.y) ^ seed));
    let s = f32(h & 255u) + f32((h >> 8u) & 255u) + f32((h >> 16u) & 255u) + f32(h >> 24u);
    return (s - 510.0) / 147.8;
}

fn value_noise(p: vec2<f32>, seed: u32) -> f32 {
    let i = vec2<i32>(floor(p));
    let f = p - floor(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = lattice(i, seed);
    let b = lattice(i + vec2<i32>(1, 0), seed);
    let c = lattice(i + vec2<i32>(0, 1), seed);
    let d = lattice(i + vec2<i32>(1, 1), seed);
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y) * NOISE_NORM;
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    let y = luma(px.rgb);
    if (!(y > 1e-6) || params.stops == 0.0) {
        textureStore(dst, id.xy, px);
        return;
    }
    let p = vec2<f32>(id.xy) + 0.5;
    let fine = value_noise(p / params.cell, pcg(params.seed)) * min(1.0, params.cell);
    let coarse = value_noise(p / (2.0 * params.cell), pcg(params.seed ^ 0x9e3779b9u))
        * min(1.0, 2.0 * params.cell);
    let r = params.rough;
    let n = ((1.0 - r) * fine + r * coarse) / sqrt((1.0 - r) * (1.0 - r) + r * r);
    let t = log2(y / GREY) / TONE_SPAN;
    let w = exp(-t * t);
    finish(id.xy, px, px.rgb * exp2(params.stops * w * n));
}
