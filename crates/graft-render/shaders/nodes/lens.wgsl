// Lens node, version 1. CPU reference: `maths::LensNode`, with the model in
// `graft_lens::Kernel` (`sources` and `gain`).
//
// Every output pixel reads the input at its distorted position: the output position, scaled by
// `zoom` about the centre (which fills the frame), times the distortion factor P(r). Red and
// blue read slightly further in or out (colour fringes). Each colour is then divided by the
// lens's vignetting at the position it was read from. Reads are bicubic (Catmull-Rom), limited
// to the four nearest texels so edges don't ring. With nothing to move (`resample` 0), pixels
// are read in place and only the vignetting is corrected.

struct Params {
    // The input's diagonal in distortion units and in vignetting units.
    diagonal_d: f32,
    diagonal_v: f32,
    zoom: f32,
    resample: f32,
    // Distortion factor P(r) = d.x + d.y r + d.z r² + d.w r³ + d4 r⁴.
    d: vec4<f32>,
    d4: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
    // Red and blue fringe factors: x + y r + z r².
    red: vec4<f32>,
    blue: vec4<f32>,
    // Vignetting k1, k2, k3.
    vig: vec4<f32>,
}

@group(0) @binding(2) var<uniform> params: Params;

// Vignetting gain at input position `p`.
fn gain(p: vec2<f32>, centre: vec2<f32>, unit_v: f32) -> f32 {
    let r = length(p - centre) * unit_v;
    let r2 = r * r;
    return 1.0 / max(1.0 + r2 * (params.vig.x + r2 * (params.vig.y + r2 * params.vig.z)), 0.05);
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let s = vec2<f32>(textureDimensions(src));
    let centre = s * 0.5;
    let p = vec2<f32>(id.xy) + 0.5;
    let unit_v = params.diagonal_v / length(s);
    if (params.resample == 0.0) {
        let c = textureLoad(src, vec2<i32>(id.xy), 0);
        finish(id.xy, c, c.rgb * gain(p, centre, unit_v));
        return;
    }
    let unit_d = params.diagonal_d / length(s);
    let q = (p - centre) * params.zoom;
    let ru = length(q) * unit_d;
    let f = params.d.x + ru * (params.d.y + ru * (params.d.z + ru * (params.d.w + ru * params.d4)));
    let g = q * f;
    let rg = length(g) * unit_d;
    let fr = params.red.x + rg * (params.red.y + rg * params.red.z);
    let fb = params.blue.x + rg * (params.blue.y + rg * params.blue.z);
    let pg = centre + g;
    let cg = bicubic(pg);
    let kg = gain(pg, centre, unit_v);
    var out = cg * kg;
    if (fr != 1.0 || fb != 1.0) {
        let pr = centre + g * fr;
        let pb = centre + g * fb;
        out.r = bicubic(pr).r * gain(pr, centre, unit_v);
        out.b = bicubic(pb).b * gain(pb, centre, unit_v);
    }
    finish(id.xy, textureLoad(src, vec2<i32>(id.xy), 0), out);
}
