// Black & White node, version 1. CPU reference: `maths::BlackWhite`.
//
// Luminance, with each colour band brightened or darkened by up to a stop (scaled by how
// coloured the pixel is), like colour filters on black-and-white film.

struct Params {
    e1: vec4<f32>,
    e2: vec4<f32>,
    centres: array<vec4<f32>, 2>,
    // Per band: stops.
    weight: array<vec4<f32>, 2>,
}

@group(0) @binding(2) var<uniform> params: Params;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    var y = luma(px.rgb);
    let ab = chroma(px.rgb);
    let ch = length(ab);
    if (ch > 1e-7) {
        let b = band(atan2(ab.y, ab.x));
        let i = u32(b.x);
        let j = (i + 1u) % 8u;
        let lo = params.weight[i / 4u][i % 4u];
        let hi = params.weight[j / 4u][j % 4u];
        y *= exp2((lo + (hi - lo) * b.y) * chroma_weight(ch, y));
    }
    finish(id.xy, px, vec3<f32>(y));
}
