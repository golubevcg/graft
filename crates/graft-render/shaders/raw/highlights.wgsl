// RAW development, pass 1: normalise the mosaic and rebuild clipped highlights.
//
// Each sensor value is black-subtracted, scaled so saturation is 1 and white-balanced. A value
// at or above its channel's saturation (`clip` × its white balance) lost its true level; it is
// rebuilt by inpaint opposed (see src/highlights.rs): the mean of the two other colours in the
// 3 × 3 around it (taken over cube roots), plus the chroma measured around the clipped areas,
// and never below what was recorded.
// Without `reconstruct`, every value clips at the lowest channel's saturation instead, which
// keeps clipped highlights neutral.
// Output: (white-balanced mosaic value, 0, 0, 1).

struct Params {
    // White balance multipliers per colour (R, G, B), green = 1.
    wb: vec4<f32>,
    // Chroma per colour (R, G, B), from the CPU.
    chroma: vec4<f32>,
    // Saturation level of the raw values.
    white: f32,
    // Fraction of saturation that counts as clipped.
    clip: f32,
    reconstruct: u32,
    _pad: u32,
}

@group(0) @binding(0) var raw: texture_2d<u32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<uniform> params: Params;
// Colour (0 R, 1 G, 2 B) and black level per position in the 6 × 6 repeating pattern.
@group(0) @binding(3) var<storage, read> pattern: array<u32, 36>;
@group(0) @binding(4) var<storage, read> black: array<f32, 36>;

// Mirror at the edges without repeating the edge pixel, so the pattern's parity is kept.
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
    let size = vec2<i32>(textureDimensions(raw));
    return u32(mirror(y, size.y) % 6) * 6u + u32(mirror(x, size.x) % 6);
}

fn value(x: i32, y: i32) -> f32 {
    let size = vec2<i32>(textureDimensions(raw));
    let p = index(x, y);
    let b = black[p];
    let raw_value = f32(textureLoad(raw, vec2<i32>(mirror(x, size.x), mirror(y, size.y)), 0).r);
    return max((raw_value - b) / (params.white - b), 0.0) * params.wb[pattern[p]];
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let x = i32(id.x);
    let y = i32(id.y);
    let c = pattern[index(x, y)];
    var v = value(x, y);
    if (params.reconstruct == 0u) {
        v = min(v, min(params.wb.r, min(params.wb.g, params.wb.b)));
    } else if (v >= params.clip * params.wb[c]) {
        var sum = vec3<f32>(0.0);
        var n = vec3<f32>(0.0);
        for (var dy = -1; dy <= 1; dy++) {
            for (var dx = -1; dx <= 1; dx++) {
                // (Not `sum[k] +=`: DirectX's compiler can't write to a computed component.)
                let k = pattern[index(x + dx, y + dy)];
                let own = select(vec3<f32>(0.0), vec3<f32>(1.0), vec3<u32>(k) == vec3<u32>(0u, 1u, 2u));
                sum += own * value(x + dx, y + dy);
                n += own;
            }
        }
        let root = pow(max(sum / max(n, vec3<f32>(1.0)), vec3<f32>(0.0)), vec3<f32>(1.0 / 3.0));
        var opposed: f32;
        if (c == 0u) {
            opposed = 0.5 * (root.g + root.b);
        } else if (c == 1u) {
            opposed = 0.5 * (root.r + root.b);
        } else {
            opposed = 0.5 * (root.r + root.g);
        }
        v = max(v, opposed * opposed * opposed + params.chroma[c]);
    }
    textureStore(dst, id.xy, vec4<f32>(v, 0.0, 0.0, 1.0));
}
