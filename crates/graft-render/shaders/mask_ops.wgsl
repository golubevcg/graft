// A node's mask tree, evaluated into buffers of one u32 per pixel (0..65535) before the node
// runs; its kernel then reads the result as a drawn mask (`coverage`, kind 4). CPU reference:
// `maths::MaskPlan::evaluate` and the functions it calls.
//
// - `invert`: dst = 1 − dst.
// - `morph`: one 1-D max (grow) or min pass along `dir`, `reach` pixels each way, a fraction
//   blending in the next pixel; four of them (x, y, both diagonals) dilate or erode by an
//   octagon. Pixels past the edge don't count.
// - `gauss`: one direction of a Gaussian (`sigma`, `radius` taps each side), edges extended.
// - `down`: half the size, each value the mean of a 2 × 2 block.
// - `up`: back up to `dst_size` from `src_size`, bilinear on pixel centres.
// - `merge`: dst = dst combined with `side` by `op` (0 union, 1 add, 2 subtract, 3 intersect,
//   4 multiply, 5 difference), mixed by `mix`.

struct Params {
    src_size: vec2<u32>,
    dst_size: vec2<u32>,
    dir: vec2<i32>,
    reach: f32,
    grow: u32,
    sigma: f32,
    radius: i32,
    op: u32,
    mix: f32,
}

@group(0) @binding(0) var<storage, read> src: array<u32>;
@group(0) @binding(1) var<storage, read_write> dst: array<u32>;
@group(0) @binding(2) var<uniform> params: Params;
@group(0) @binding(3) var<storage, read> side: array<u32>;

const ONE: f32 = 65535.0;

fn store(v: f32) -> u32 {
    return u32(clamp(v, 0.0, 1.0) * ONE + 0.5);
}

fn read_src(x: i32, y: i32) -> u32 {
    return src[u32(y) * params.src_size.x + u32(x)];
}

fn inside(x: i32, y: i32) -> bool {
    return x >= 0 && y >= 0 && x < i32(params.src_size.x) && y < i32(params.src_size.y);
}

fn pick(a: u32, b: u32) -> u32 {
    if (params.grow == 1u) {
        return max(a, b);
    }
    return min(a, b);
}

@compute @workgroup_size(16, 16)
fn invert(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= params.dst_size.x || id.y >= params.dst_size.y) {
        return;
    }
    let i = id.y * params.dst_size.x + id.x;
    dst[i] = 65535u - dst[i];
}

@compute @workgroup_size(16, 16)
fn morph(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= params.dst_size.x || id.y >= params.dst_size.y) {
        return;
    }
    let x = i32(id.x);
    let y = i32(id.y);
    let whole = i32(floor(params.reach));
    let frac = params.reach - f32(whole);
    let d = params.dir;
    var best = read_src(x, y);
    for (var k = 1; k <= whole; k++) {
        if (inside(x - k * d.x, y - k * d.y)) {
            best = pick(best, read_src(x - k * d.x, y - k * d.y));
        }
        if (inside(x + k * d.x, y + k * d.y)) {
            best = pick(best, read_src(x + k * d.x, y + k * d.y));
        }
    }
    if (frac > 0.0) {
        let k = whole + 1;
        var next = best;
        if (inside(x - k * d.x, y - k * d.y)) {
            next = pick(next, read_src(x - k * d.x, y - k * d.y));
        }
        if (inside(x + k * d.x, y + k * d.y)) {
            next = pick(next, read_src(x + k * d.x, y + k * d.y));
        }
        best = u32(f32(best) + (f32(next) - f32(best)) * frac + 0.5);
    }
    dst[id.y * params.dst_size.x + id.x] = best;
}

@compute @workgroup_size(16, 16)
fn gauss(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= params.dst_size.x || id.y >= params.dst_size.y) {
        return;
    }
    let x = i32(id.x);
    let y = i32(id.y);
    let k = -0.5 / (params.sigma * params.sigma);
    let last = vec2<i32>(params.src_size) - 1;
    var sum = 0.0;
    var total = 0.0;
    for (var j = -params.radius; j <= params.radius; j++) {
        let s = clamp(vec2<i32>(x, y) + j * params.dir, vec2<i32>(0), last);
        let w = exp(f32(j * j) * k);
        sum += f32(read_src(s.x, s.y)) * w;
        total += w;
    }
    dst[id.y * params.dst_size.x + id.x] = u32(sum / total + 0.5);
}

@compute @workgroup_size(16, 16)
fn down(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= params.dst_size.x || id.y >= params.dst_size.y) {
        return;
    }
    let last = vec2<u32>(params.src_size) - 1u;
    var sum = 0.0;
    for (var dy = 0u; dy < 2u; dy++) {
        for (var dx = 0u; dx < 2u; dx++) {
            let s = min(2u * id.xy + vec2<u32>(dx, dy), last);
            sum += f32(src[s.y * params.src_size.x + s.x]);
        }
    }
    dst[id.y * params.dst_size.x + id.x] = u32(sum * 0.25 + 0.5);
}

fn src_clamped(x: i32, y: i32) -> f32 {
    let s = clamp(vec2<i32>(x, y), vec2<i32>(0), vec2<i32>(params.src_size) - 1);
    return f32(read_src(s.x, s.y));
}

@compute @workgroup_size(16, 16)
fn up(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= params.dst_size.x || id.y >= params.dst_size.y) {
        return;
    }
    let scale = vec2<f32>(params.src_size) / vec2<f32>(params.dst_size);
    let p = (vec2<f32>(id.xy) + 0.5) * scale - 0.5;
    let f0 = floor(p);
    let f = p - f0;
    let x0 = i32(f0.x);
    let y0 = i32(f0.y);
    let top = src_clamped(x0, y0) + (src_clamped(x0 + 1, y0) - src_clamped(x0, y0)) * f.x;
    let bottom = src_clamped(x0, y0 + 1) + (src_clamped(x0 + 1, y0 + 1) - src_clamped(x0, y0 + 1)) * f.x;
    dst[id.y * params.dst_size.x + id.x] = u32(top + (bottom - top) * f.y + 0.5);
}

@compute @workgroup_size(16, 16)
fn merge(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= params.dst_size.x || id.y >= params.dst_size.y) {
        return;
    }
    let i = id.y * params.dst_size.x + id.x;
    let a = f32(dst[i]) / ONE;
    let b = f32(side[i]) / ONE;
    var m = max(a, b);
    switch params.op {
        case 1u: {
            m = min(a + b, 1.0);
        }
        case 2u: {
            m = a * (1.0 - b);
        }
        case 3u: {
            m = min(a, b);
        }
        case 4u: {
            m = a * b;
        }
        case 5u: {
            m = abs(a - b);
        }
        default: {}
    }
    dst[i] = store(a + (m - a) * params.mix);
}
