// Film node, version 1. CPU reference: `film::FilmNode` (the stocks and papers are data, in
// graft-core's `film/`).
//
// Scene light → a stock's negative → a paper print → a scan, in passes (the renderer runs
// them and caches what they make; see `Renderer::encode_film`):
//
// - `bright` (half size): the light that halates: the bottom (red) layer's exposure above a
//   soft threshold. The renderer spreads it wide (`film_blur.wgsl`) into the halation texture.
// - `negative`: each layer's exposure through the stock's sensitivities, plus the halation
//   spread past bright areas, its
//   characteristic curve (toe, straight section, soft shoulder) to density, interlayer
//   effects. Density above base.
// - `scan` (half size): the print and scan without grain (bloom's source, spread wide).
// - `main`: development edge effects (density pushed away from its local mean), grain in
//   density, the print (the printer's light through the negative onto the paper's curves, the
//   dyes) and the scan (paper white at 1, the paper's black at 0), bloom, then the node's mask
//   and Mix. With Print off, the negative itself is scanned.
// Output is display-referred, 0..1.

// 32 vec4s; xyz per channel (see `FilmNode::uniform`).
struct Params {
    v: array<vec4<f32>, 32>,
}

@group(0) @binding(2) var<uniform> params: Params;
// `negative`: the halation (half size); `scan`, `main`: the density.
@group(0) @binding(5) var aux: texture_2d<f32>;
// `main`: bloom's glow (half size).
@group(0) @binding(6) var glow: texture_2d<f32>;
// `scan`, `main`: the density's local mean (a pyramid level), for edge effects.
@group(0) @binding(7) var edges: texture_2d<f32>;

const LOG2_10: f32 = 3.321928;
const LOG10_2: f32 = 0.30103;
// Smoothstep-interpolated value noise has ~0.743 of the lattice's standard deviation.
const NOISE_NORM: f32 = 1.346;

fn row(i: u32) -> vec3<f32> {
    return params.v[i].xyz;
}

fn mul3(first: u32, v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(row(first), v), dot(row(first + 1u), v), dot(row(first + 2u), v));
}

fn softplus(z: vec3<f32>) -> vec3<f32> {
    return select(log(1.0 + exp(z)), z, z > vec3<f32>(20.0));
}

// `v` levelled off towards `range` with hardness `n`.
fn shoulder(v: vec3<f32>, range: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    return v / pow(1.0 + pow(v / range, n), 1.0 / n);
}

// `t` read between texels at `uv` (0..1 of the texture), edges clamped.
fn bilinear(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
    let dims = vec2<i32>(textureDimensions(t));
    let s = uv * vec2<f32>(dims) - 0.5;
    let i = floor(s);
    let f = s - i;
    let last = dims - 1;
    let i0 = clamp(vec2<i32>(i), vec2<i32>(0), last);
    let i1 = clamp(vec2<i32>(i) + 1, vec2<i32>(0), last);
    let a = textureLoad(t, i0, 0);
    let b = textureLoad(t, vec2<i32>(i1.x, i0.y), 0);
    let c = textureLoad(t, vec2<i32>(i0.x, i1.y), 0);
    let d = textureLoad(t, i1, 0);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// Pixel `p`'s centre in 0..1 of an image of `dims`.
fn uv_in(dims: vec2<u32>, p: vec2<u32>) -> vec2<f32> {
    return (vec2<f32>(p) + 0.5) / vec2<f32>(dims);
}

// Pixel `i` (0..3) of the 2 × 2 block under half-size texel `id`, within `last`.
fn block(id: vec2<u32>, i: u32, last: vec2<u32>) -> vec2<u32> {
    return min(id * 2u + vec2<u32>(i & 1u, i >> 1u), last);
}

// Scene light as the film sees it: a display-referred photo (a JPEG) first expanded through the
// inverse of a Look curve, display white (where a JPEG clips) to its white point.
fn scene(rgb: vec3<f32>) -> vec3<f32> {
    let s = params.v[28];
    if (s.w == 0.0) {
        return rgb;
    }
    let y = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    return pow(max(s.z * y / (s.x - y), vec3<f32>(1e-20)), vec3<f32>(1.0 / s.y));
}

// Each layer's exposure.
fn exposure(rgb: vec3<f32>) -> vec3<f32> {
    return max(mul3(0u, scene(rgb)), vec3<f32>(1e-10));
}

// Each layer's density above base, after interlayer effects.
fn develop(e: vec3<f32>) -> vec3<f32> {
    let x = log2(e) * LOG10_2;
    let soft = row(4u);
    let u = soft * softplus((x - row(3u)) / soft);
    return mul3(9u, shoulder(row(5u) * u, row(6u), row(7u)));
}

// Density above base → display-referred: the print and its scan, or the negative scanned.
fn print(d: vec3<f32>) -> vec3<f32> {
    let mode = u32(params.v[8].w);
    if (mode == 2u) {
        let y = pow(max(max(d, vec3<f32>(0.0)) / row(24u), vec3<f32>(1e-10)), row(25u));
        return y / pow(1.0 + y * y * y * y, vec3<f32>(0.25));
    }
    let exposure = row(12u) - row(8u) - d;
    var x = exposure;
    if (mode == 1u) {
        let total = dot(row(21u), exp2(exposure * LOG2_10));
        x = vec3<f32>(log2(max(total, 1e-30)) * LOG10_2);
    }
    let soft = row(14u);
    let v = mul3(18u, shoulder(row(15u) * soft * softplus(x / soft), row(16u), row(17u)));
    let r = exp2(-(row(13u) + v) * LOG2_10);
    return max((r - row(22u)) / (row(23u) - row(22u)), vec3<f32>(0.0));
}

// ── Grain ──────────────────────────────────────────────────────────────────────────────────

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

// Clumps at half, once and twice `cell` (micrometres on the film), at film position `u`
// (micrometres); each octave as averaged over a pixel of `pixel` micrometres. Standard
// deviation 1 where the cells are larger than the pixels.
fn clumps(u: vec2<f32>, cell: f32, pixel: f32, seed: u32) -> f32 {
    var n = 0.0;
    for (var o = 0u; o < 3u; o++) {
        let c = cell * select(select(2.0, 1.0, o == 1u), 0.5, o == 0u);
        let w = select(select(0.4, 0.85, o == 1u), 0.35, o == 0u);
        n += w * value_noise(u / c, pcg(seed + o * 0x9e3779b9u)) * min(1.0, c / pixel);
    }
    return n / 1.0025;
}

// Grain in density at pixel `id` for density `d` (above base): a field shared by the layers
// and one each, partly correlated; stronger where the density is.
fn grain(id: vec2<u32>, d: vec3<f32>) -> vec3<f32> {
    let g = params.v[29];
    if (g.x == 0.0) {
        return vec3<f32>(0.0);
    }
    let cells = params.v[30];
    let pixel = params.v[31].x;
    let u = (vec2<f32>(id) + 0.5) * pixel;
    let seed = bitcast<u32>(g.w);
    var n = vec3<f32>(g.y * clumps(u, cells.w, pixel, seed));
    if (g.z > 0.0) {
        n += g.z * vec3<f32>(
            clumps(u, cells.x, pixel, pcg(seed ^ 1u)),
            clumps(u, cells.y, pixel, pcg(seed ^ 2u)),
            clumps(u, cells.z, pixel, pcg(seed ^ 3u)),
        );
    }
    return g.x * sqrt(max(d, vec3<f32>(0.0)) + 0.04) * n;
}

// Density above base at pixel `p`, with edge effects.
fn developed(p: vec2<u32>) -> vec3<f32> {
    let d = textureLoad(aux, p, 0).rgb;
    let k = params.v[31].y;
    if (k == 0.0) {
        return d;
    }
    let mean = bilinear(edges, uv_in(textureDimensions(aux), p)).rgb;
    return d + k * (d - mean);
}

// ── Passes ─────────────────────────────────────────────────────────────────────────────────

@compute @workgroup_size(16, 16)
fn bright(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let h = params.v[26];
    let last = textureDimensions(src) - 1u;
    var sum = 0.0;
    for (var i = 0u; i < 4u; i++) {
        let e = exposure(textureLoad(src, block(id.xy, i, last), 0).rgb).x;
        sum += e * smoothstep(h.x, h.y, log2(e) * LOG10_2);
    }
    textureStore(dst, id.xy, vec4<f32>(sum * 0.25, 0.0, 0.0, 1.0));
}

@compute @workgroup_size(16, 16)
fn negative(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    var e = exposure(textureLoad(src, id.xy, 0).rgb);
    let h = params.v[26];
    if (h.z > 0.0) {
        // Only what spreads past the light's own area: a stock's curves are measured on even
        // patches, so an even area's own halation is in them already.
        let own = e.x * smoothstep(h.x, h.y, log2(e.x) * LOG10_2);
        e += h.z * row(27u) * max(bilinear(aux, uv_in(size, id.xy)).x - own, 0.0);
    }
    textureStore(dst, id.xy, vec4<f32>(develop(e), 1.0));
}

@compute @workgroup_size(16, 16)
fn scan(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let last = textureDimensions(aux) - 1u;
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i < 4u; i++) {
        sum += print(developed(block(id.xy, i, last)));
    }
    textureStore(dst, id.xy, vec4<f32>(sum * 0.25, 1.0));
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    let d = developed(id.xy);
    var y = print(d + grain(id.xy, d));
    let bloom = params.v[31].z;
    if (bloom > 0.0) {
        y = mix(y, bilinear(glow, uv_in(size, id.xy)).rgb, bloom);
    }
    finish(id.xy, px, y);
}
