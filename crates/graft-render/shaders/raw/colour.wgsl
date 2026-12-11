// RAW development, pass 3: red and blue everywhere, by colour differences.
//
// Red and blue vary much more smoothly relative to green than on their own, so each missing
// value is green plus the distance-weighted average of (colour − green) at the nearby pixels of
// that colour: radius 1 for Bayer (the two or four nearest), 2 for X-Trans.
// Input: (mosaic value, green) from pass 2. Output: white-balanced camera RGB.

struct Params {
    radius: i32,
    _pad0: i32,
    _pad1: i32,
    _pad2: i32,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<uniform> params: Params;
@group(0) @binding(3) var<storage, read> pattern: array<u32, 36>;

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

fn at(x: i32, y: i32) -> vec2<i32> {
    let size = vec2<i32>(textureDimensions(src));
    return vec2<i32>(mirror(x, size.x), mirror(y, size.y));
}

fn colour(p: vec2<i32>) -> u32 {
    return pattern[u32(p.y % 6) * 6u + u32(p.x % 6)];
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let x = i32(id.x);
    let y = i32(id.y);
    let here = textureLoad(src, vec2<i32>(x, y), 0).xy;
    let own = colour(vec2<i32>(x, y));
    // Red and blue in turn. (Kept apart rather than in `rgb[t]`: DirectX's compiler can't write
    // to a computed component.)
    var red = here.x;
    var blue = here.x;
    for (var t = 0u; t < 3u; t += 2u) {
        if (own == t) {
            continue;
        }
        var sum = 0.0;
        var weights = 0.0;
        for (var dy = -params.radius; dy <= params.radius; dy++) {
            for (var dx = -params.radius; dx <= params.radius; dx++) {
                if (dx == 0 && dy == 0) {
                    continue;
                }
                let p = at(x + dx, y + dy);
                if (colour(p) == t) {
                    let n = textureLoad(src, p, 0).xy;
                    let w = 1.0 / f32(dx * dx + dy * dy);
                    sum += w * (n.x - n.y);
                    weights += w;
                }
            }
        }
        let v = here.y + sum / max(weights, 1e-6);
        if (t == 0u) {
            red = v;
        } else {
            blue = v;
        }
    }
    textureStore(dst, id.xy, vec4<f32>(red, here.y, blue, 1.0));
}
