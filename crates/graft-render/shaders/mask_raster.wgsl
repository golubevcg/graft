// Drawn masks (Bezier, Paint), rasterised into a buffer of one u32 per pixel (0..65535) at the
// masked node's size; the node kernels read it (`coverage`, kind 4). CPU reference:
// `maths::rasterise`.
//
// - `clear`: zeroes the buffer.
// - `bezier`: the closed polygon `points` (the flattened path, pixels): inside or out by the
//   even-odd rule, softened over `half` pixels either side of the edge.
// - `paint`: one piece of a stroke (a polyline), over its box from `base`: coverage falls from
//   1 inside `inner` to 0 at `radius`, times `opacity`. Painting keeps the larger value,
//   erasing the smaller of the value and 1 − coverage, so a stroke's overlapping pieces
//   don't count twice, and strokes apply in order.

struct Params {
    size: vec2<u32>,
    base: vec2<u32>,
    count: u32,
    erase: u32,
    radius: f32,
    inner: f32,
    opacity: f32,
    half: f32,
    _pad: vec2<f32>,
}

@group(0) @binding(0) var<storage, read_write> raster: array<atomic<u32>>;
@group(0) @binding(1) var<storage, read> points: array<vec2<f32>>;
@group(0) @binding(2) var<uniform> params: Params;

const ONE: f32 = 65535.0;

fn segment_distance(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let ab = b - a;
    let len2 = dot(ab, ab);
    var t = 0.0;
    if (len2 > 0.0) {
        t = clamp(dot(p - a, ab) / len2, 0.0, 1.0);
    }
    return length(p - a - ab * t);
}

@compute @workgroup_size(16, 16)
fn clear(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= params.size.x || id.y >= params.size.y) {
        return;
    }
    atomicStore(&raster[id.y * params.size.x + id.x], 0u);
}

@compute @workgroup_size(16, 16)
fn bezier(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= params.size.x || id.y >= params.size.y) {
        return;
    }
    let p = vec2<f32>(id.xy) + 0.5;
    var d = 3.4e38;
    var inside = false;
    for (var i = 0u; i < params.count; i++) {
        let a = points[i];
        let b = points[(i + 1u) % params.count];
        d = min(d, segment_distance(p, a, b));
        if ((a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x)) {
            inside = !inside;
        }
    }
    var s = -d;
    if (inside) {
        s = d;
    }
    let v = smoothstep(-params.half, params.half, s);
    atomicStore(&raster[id.y * params.size.x + id.x], u32(round(clamp(v, 0.0, 1.0) * ONE)));
}

@compute @workgroup_size(16, 16)
fn paint(@builtin(global_invocation_id) id: vec3<u32>) {
    let pixel = id.xy + params.base;
    if (pixel.x >= params.size.x || pixel.y >= params.size.y) {
        return;
    }
    let p = vec2<f32>(pixel) + 0.5;
    var d = 3.4e38;
    if (params.count == 1u) {
        d = length(p - points[0]);
    }
    for (var i = 0u; i + 1u < params.count; i++) {
        d = min(d, segment_distance(p, points[i], points[i + 1u]));
    }
    let c = 1.0 - smoothstep(params.inner, params.radius, d);
    let q = u32(round(clamp(c * params.opacity, 0.0, 1.0) * ONE));
    let at = pixel.y * params.size.x + pixel.x;
    if (params.erase == 1u) {
        atomicMin(&raster[at], 65535u - q);
    } else {
        atomicMax(&raster[at], q);
    }
}
