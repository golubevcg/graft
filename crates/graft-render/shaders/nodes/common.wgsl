// Shared prelude of every node kernel (prepended to each nodes/*.wgsl).
//
// A node kernel reads its input at the same pixel grid (or offset, for Border) and writes one
// output texel per invocation, in linear light, through `finish`, which applies the node's
// mask. Values are never clamped between nodes.
// Constants here and in each kernel must match src/maths.rs, the CPU reference.

const GREY: f32 = 0.18;
// Luminance weights of the working space, linear Rec.2020.
const LUMA: vec3<f32> = vec3<f32>(0.2627002, 0.6779981, 0.0593017);

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba16float, write>;

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, LUMA);
}

// ── The node's mask (its second input; see maths::MaskShape) ─────────────────────────────────

struct Mask {
    // 0: none, 1: linear gradient, 2: radial gradient, 3: luminance range, 4: drawn (Bezier,
    // Paint: read from `mask_raster`), 5: colour range.
    kind: f32,
    invert: f32,
    // Linear: a, b the unit direction it rises towards, c the line's position (0..1 from that
    // side), d the feather (0..1 of the image's extent). Radial: a, b the centre, c, d the
    // width and height (fractions of the image), e the feather. Luminance: a, b the low and
    // high ends (0..1, perceptual), c the smoothness. Colour range: a, b the hues' angles in
    // the chroma frame (from a round to b), c their soft edge (radians), d the relative chroma
    // needed and e its soft edge.
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    // The node's Mix (0..1): how much of its result shows (1: all of it, exactly).
    mix: f32,
}

@group(0) @binding(3) var<uniform> mask: Mask;
// A drawn mask, rasterised at this image's size: one value per pixel, 0..65535 (see
// `mask_raster.wgsl`). A placeholder for the other kinds.
@group(0) @binding(4) var<storage, read> mask_raster: array<u32>;

// How much of `c` is in the colour range's hues and saturation (see maths::colour_range). The
// chroma frame is maths::ChromaFrame's: e1 towards red, e2 turned so green is at a positive
// angle.
fn colour_range(c: vec3<f32>) -> f32 {
    let pi = 3.14159265;
    let e1 = normalize(vec3<f32>(1.0, 0.0, 0.0) - vec3<f32>(LUMA.x));
    var e2 = normalize(cross(LUMA, e1));
    if (dot(vec3<f32>(0.0, 1.0, 0.0) - vec3<f32>(LUMA.y), e2) < 0.0) {
        e2 = -e2;
    }
    let d = c - vec3<f32>(luma(c));
    let uv = vec2<f32>(dot(d, e1), dot(d, e2));
    let chroma = length(uv) / max(luma(c), 1e-4);
    let mid = (mask.a + mask.b) * 0.5;
    let half_width = (mask.b - mask.a) * 0.5;
    let x = atan2(uv.y, uv.x) - mid + pi;
    let delta = x - 2.0 * pi * floor(x / (2.0 * pi)) - pi;
    let hue = 1.0 - smoothstep(half_width, half_width + max(mask.c, 1e-3), abs(delta));
    let sat = smoothstep(mask.d - mask.e - 1e-3, mask.d + mask.e, chroma);
    return hue * sat;
}

// How much of the node's result shows at pixel `id`, where its input is `input`: 1 unmasked.
fn coverage(id: vec2<u32>, input: vec3<f32>) -> f32 {
    return coverage_in(id, input, vec2<f32>(textureDimensions(dst)));
}

// `coverage` on an image of `size` pixels.
fn coverage_in(id: vec2<u32>, input: vec3<f32>, size: vec2<f32>) -> f32 {
    let kind = u32(mask.kind);
    if (kind == 0u) {
        return 1.0;
    }
    let p = vec2<f32>(id) + 0.5;
    var m = 1.0;
    if (kind == 1u) {
        let n = vec2<f32>(mask.a, mask.b);
        let half = abs(n.x) * size.x * 0.5 + abs(n.y) * size.y * 0.5;
        let s = dot(p - size * 0.5, n);
        let line = half * (1.0 - 2.0 * mask.c);
        let f = max(mask.d * 2.0 * half, 1.0);
        m = smoothstep(line - f * 0.5, line + f * 0.5, s);
    } else if (kind == 4u) {
        m = f32(mask_raster[id.y * u32(size.x) + id.x]) / 65535.0;
    } else if (kind == 2u) {
        let radius = max(vec2<f32>(mask.c, mask.d) * size * 0.5, vec2<f32>(0.5));
        let r = length((p - vec2<f32>(mask.a, mask.b) * size) / radius);
        m = 1.0 - smoothstep(min(1.0 - mask.e, 0.9999), 1.0, r);
    } else if (kind == 5u) {
        m = colour_range(input);
    } else {
        let l = pow(clamp(luma(input), 1e-8, 1.0), 1.0 / 2.2);
        let s = max(mask.c * 0.5, 1e-3);
        m = smoothstep(mask.a - s, mask.a, l) * (1.0 - smoothstep(mask.b, mask.b + s, l));
    }
    if (mask.invert > 0.5) {
        m = 1.0 - m;
    }
    return m;
}

// Writes the node's result `out` for pixel `id` (whose input texel is `px`), through the mask.
fn finish(id: vec2<u32>, px: vec4<f32>, out: vec3<f32>) {
    if (mask.kind == 0.0) {
        if (mask.mix >= 1.0) {
            textureStore(dst, id, vec4<f32>(out, px.a));
        } else {
            textureStore(dst, id, vec4<f32>(px.rgb + (out - px.rgb) * mask.mix, px.a));
        }
        return;
    }
    let m = coverage(id, px.rgb) * mask.mix;
    textureStore(dst, id, vec4<f32>(px.rgb + (out - px.rgb) * m, px.a));
}
