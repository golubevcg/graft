// White Balance node, version 1. CPU reference: `maths::WhiteBalance`.
//
// A 3 × 3 matrix in the working space: Bradford adaptation from the light set by Temperature
// and Tint to D65 (see colour::white_balance).

struct Params {
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
}

@group(0) @binding(2) var<uniform> params: Params;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    let c = px.rgb;
    finish(id.xy, px, vec3<f32>(dot(params.m0.xyz, c), dot(params.m1.xyz, c), dot(params.m2.xyz, c)));
}
