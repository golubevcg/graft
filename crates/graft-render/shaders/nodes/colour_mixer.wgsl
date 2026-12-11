// Colour Mixer node, version 1. CPU reference: `maths::ColourMixer`.
//
// Per colour band (interpolated between the two nearest): turns the hue (up to ±30°), scales
// the chroma (saturation) and changes the luminance by up to a stop, scaled by how coloured
// the pixel is, so greys keep their brightness.

struct Params {
    e1: vec4<f32>,
    e2: vec4<f32>,
    centres: array<vec4<f32>, 2>,
    // Per band: hue turn (radians), saturation change (−1..1), luminance change (stops).
    hue: array<vec4<f32>, 2>,
    sat: array<vec4<f32>, 2>,
    lum: array<vec4<f32>, 2>,
}

@group(0) @binding(2) var<uniform> params: Params;

fn at(which: u32, b: vec2<f32>) -> f32 {
    let i = u32(b.x);
    let j = (i + 1u) % 8u;
    var lo = 0.0;
    var hi = 0.0;
    if (which == 0u) {
        lo = params.hue[i / 4u][i % 4u];
        hi = params.hue[j / 4u][j % 4u];
    } else if (which == 1u) {
        lo = params.sat[i / 4u][i % 4u];
        hi = params.sat[j / 4u][j % 4u];
    } else {
        lo = params.lum[i / 4u][i % 4u];
        hi = params.lum[j / 4u][j % 4u];
    }
    return lo + (hi - lo) * b.y;
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    let y = luma(px.rgb);
    let ab = chroma(px.rgb);
    let ch = length(ab);
    if (!(ch > 1e-7)) {
        finish(id.xy, px, px.rgb);
        return;
    }
    let b = band(atan2(ab.y, ab.x));
    let shift = at(0u, b);
    let f = max(1.0 + at(1u, b), 0.0);
    let gain = exp2(at(2u, b) * chroma_weight(ch, y));
    let cs = cos(shift);
    let sn = sin(shift);
    let a2 = (ab.x * cs - ab.y * sn) * f;
    let b2 = (ab.x * sn + ab.y * cs) * f;
    finish(id.xy, px, (vec3<f32>(y) + a2 * params.e1.xyz + b2 * params.e2.xyz) * gain);
}
