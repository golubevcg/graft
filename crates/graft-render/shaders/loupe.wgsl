// The loupe: a rounded square showing the viewed output magnified, drawn into a texture of its
// own (Rgba8Unorm with straight alpha, as the viewer texture) with room for its shadow.
//
// Back to front: a small soft shadow (0 6 16 px, black 30%); the picture, magnified, plainly
// in the middle and bending near the edge like a loupe's glass (`bulge`); a soft inner shadow
// at the rim (14 px, black 28%); the faint crosshair (strong zooms); and a double outline
// inside the edge, light 1.5 px over dark 1 px, which reads on bright and dark parts of the
// photo alike. Sizes are logical pixels times `scale`.

struct Params {
    // Source texel at the centre of texture pixel (0, 0), and source texels per texture pixel.
    first: vec2<f32>,
    step: vec2<f32>,
    // The square: top-left and side, texture pixels; corner radius.
    corner: vec2<f32>,
    side: f32,
    radius: f32,
    // Texture pixels per logical pixel.
    scale: f32,
    // Crosshair: opacity (0 hides it), line width (whole pixels), centre (texture pixels).
    cross_alpha: f32,
    cross_width: f32,
    _pad: f32,
    cross: vec2<f32>,
    _pad2: vec2<f32>,
    // Rows of working space -> display primaries.
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;
@group(0) @binding(2) var dst: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(3) var<uniform> params: Params;
@group(0) @binding(4) var<storage, read> curve: array<f32>;

const CURVE_SIZE: u32 = 4096u;
// The edge's bend (graft-render/src/loupe.rs, `Loupe::EDGE_WIDTH` and `EDGE_BULGE`).
const EDGE_WIDTH: f32 = 26.0;
const EDGE_BULGE: f32 = 0.3;
const LIGHT: vec3<f32> = vec3<f32>(0.902, 0.910, 0.922); // #E6E8EB

fn encode_channel(v: f32, channel: u32) -> f32 {
    let x = clamp(v, 0.0, 1.0) * f32(CURVE_SIZE - 1u);
    let i = min(u32(x), CURVE_SIZE - 2u);
    let f = x - f32(i);
    let base = channel * CURVE_SIZE;
    return mix(curve[base + i], curve[base + i + 1u], f);
}

fn encode(linear: vec3<f32>) -> vec3<f32> {
    let d = vec3<f32>(dot(params.m0.xyz, linear), dot(params.m1.xyz, linear), dot(params.m2.xyz, linear));
    return vec3<f32>(encode_channel(d.r, 0u), encode_channel(d.g, 1u), encode_channel(d.b, 2u));
}

// Signed distance to a rounded box (negative inside).
fn rounded_box(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half + r;
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

// Abramowitz and Stegun 7.1.27 (error below 5e-4).
fn erf(x: f32) -> f32 {
    let a = abs(x);
    let t = 1.0 + (0.278393 + (0.230389 + (0.000972 + 0.078108 * a) * a) * a) * a;
    let r = 1.0 - 1.0 / (t * t * t * t);
    return select(r, -r, x < 0.0);
}

// How much of a Gaussian blur (`blur` px, CSS-style: sigma = blur / 2) of a shape covers a
// point at signed distance `d` from it.
fn blurred(d: f32, blur: f32) -> f32 {
    return 0.5 * (1.0 - erf(d / (0.7071 * blur)));
}

// How much further out than plain magnification a pixel `depth` px inside the edge looks:
// nothing in the middle, up to 1 + EDGE_BULGE at the edge, so the picture bends there.
fn bulge(depth: f32) -> f32 {
    let t = 1.0 - smoothstep(0.0, EDGE_WIDTH * params.scale, depth);
    return 1.0 + EDGE_BULGE * t * t;
}

// Coverage of the band [start, end] of depth, one pixel of anti-aliasing at each end.
fn band(depth: f32, start: f32, end: f32) -> f32 {
    return clamp(min(depth - start + 0.5, end - depth + 0.5), 0.0, 1.0);
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let s = params.scale;
    let p = vec2<f32>(id.xy) + 0.5;
    let half = vec2<f32>(params.side * 0.5);
    let centre = params.corner + half;
    let sd = rounded_box(p - centre, half, params.radius);

    // Outer shadow.
    let shadow_d = rounded_box(p - centre - vec2<f32>(0.0, 6.0 * s), half, params.radius);
    var out = vec4<f32>(0.0, 0.0, 0.0, 0.30 * blurred(shadow_d, 16.0 * s));

    let inside = clamp(0.5 - sd, 0.0, 1.0);
    if (inside > 0.0) {
        let depth = -sd;
        let middle = params.first + (centre - 0.5) * params.step;
        let texel = middle + (p - centre) * bulge(depth) * params.step;
        let uv = texel / vec2<f32>(textureDimensions(src));
        var c = encode(textureSampleLevel(src, src_sampler, uv, 0.0).rgb);

        // Inner shadow: the outside of the square, blurred, over the picture.
        c *= 1.0 - 0.28 * blurred(depth, 14.0 * s);

        // Crosshair: two short lines through the focus point.
        let a = abs(p - params.cross);
        let w = params.cross_width * 0.5;
        let arm = 6.0 * s;
        let h = clamp(w - a.y + 0.5, 0.0, 1.0) * clamp(arm - a.x + 0.5, 0.0, 1.0);
        let v = clamp(w - a.x + 0.5, 0.0, 1.0) * clamp(arm - a.y + 0.5, 0.0, 1.0);
        c = mix(c, LIGHT, params.cross_alpha * max(h, v));

        // Double outline: light outside, dark just inside it.
        let outer = 1.5 * s;
        c = mix(c, vec3<f32>(0.0), 0.55 * band(depth, outer, outer + s));
        c = mix(c, LIGHT, 0.88 * clamp(outer - depth + 0.5, 0.0, 1.0));

        out = vec4<f32>(c, 1.0) * inside + out * (1.0 - inside);
    }
    // Worked out premultiplied; stored straight.
    textureStore(dst, id.xy, vec4<f32>(out.rgb / max(out.a, 1e-4), out.a));
}
