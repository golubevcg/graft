// RAW development, pass 2: estimate green everywhere.
//
// Input: the white-balanced mosaic from pass 1 (highlights.wgsl). Output: (mosaic value, green,
// 0, 1) per pixel.
//
// Green at red and blue pixels:
// - Bayer: Hamilton-Adams. Horizontal and vertical estimates (average of the two greens plus a
//   second-order correction from the pixel's own colour), and the direction with the smaller
//   gradient wins. Sharp along edges, no zipper.
// - X-Trans: the average of the green neighbours (direct ones; diagonal ones only when there
//   are fewer than two direct). Simple and a little soft; a dedicated X-Trans method comes later.

struct Params {
    xtrans: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

@group(0) @binding(0) var mosaic: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<uniform> params: Params;
// Colour (0 R, 1 G, 2 B) per position in the 6 × 6 repeating pattern.
@group(0) @binding(3) var<storage, read> pattern: array<u32, 36>;

// Mirror at the edges without repeating the edge pixel, so Bayer parity is kept.
fn mirror(v: i32, n: i32) -> i32 {
    var x = v;
    if (x < 0) {
        x = -x;
    }
    if (x >= n) {
        x = 2 * (n - 1) - x;
    }
    return clamp(x, 0, n - 1);
}

fn index(x: i32, y: i32) -> u32 {
    let size = vec2<i32>(textureDimensions(mosaic));
    return u32(mirror(y, size.y) % 6) * 6u + u32(mirror(x, size.x) % 6);
}

fn colour(x: i32, y: i32) -> u32 {
    return pattern[index(x, y)];
}

fn value(x: i32, y: i32) -> f32 {
    let size = vec2<i32>(textureDimensions(mosaic));
    return textureLoad(mosaic, vec2<i32>(mirror(x, size.x), mirror(y, size.y)), 0).r;
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let x = i32(id.x);
    let y = i32(id.y);
    let v = value(x, y);
    var g = v;
    if (colour(x, y) != 1u) {
        if (params.xtrans == 0u) {
            let l = value(x - 1, y);
            let r = value(x + 1, y);
            let u = value(x, y - 1);
            let d = value(x, y + 1);
            let lap_h = 2.0 * v - value(x - 2, y) - value(x + 2, y);
            let lap_v = 2.0 * v - value(x, y - 2) - value(x, y + 2);
            let gh = (l + r) * 0.5 + lap_h * 0.25;
            let gv = (u + d) * 0.5 + lap_v * 0.25;
            let dh = abs(l - r) + abs(lap_h);
            let dv = abs(u - d) + abs(lap_v);
            if (dh < dv) {
                g = gh;
            } else if (dv < dh) {
                g = gv;
            } else {
                g = (gh + gv) * 0.5;
            }
        } else {
            var sum = 0.0;
            var n = 0.0;
            let direct = array<vec2<i32>, 4>(vec2(-1, 0), vec2(1, 0), vec2(0, -1), vec2(0, 1));
            for (var i = 0; i < 4; i++) {
                let q = vec2<i32>(x, y) + direct[i];
                if (colour(q.x, q.y) == 1u) {
                    sum += value(q.x, q.y);
                    n += 1.0;
                }
            }
            if (n < 2.0) {
                let diagonal = array<vec2<i32>, 4>(vec2(-1, -1), vec2(1, -1), vec2(-1, 1), vec2(1, 1));
                for (var i = 0; i < 4; i++) {
                    let q = vec2<i32>(x, y) + diagonal[i];
                    if (colour(q.x, q.y) == 1u) {
                        sum += 0.5 * value(q.x, q.y);
                        n += 0.5;
                    }
                }
            }
            g = sum / max(n, 1e-6);
        }
    }
    textureStore(dst, id.xy, vec4<f32>(v, g, 0.0, 1.0));
}
