// Transform node, version 1. CPU reference: `maths::TransformNode`.
//
// Each output pixel reads the input through the inverse of Transform's warp (a homography: see
// graft_core::transform_matrix), bicubic. Past the photo it is black.

struct Params {
    // Output pixel position (homogeneous) → input.
    row0: vec4<f32>,
    row1: vec4<f32>,
    row2: vec4<f32>,
}

@group(0) @binding(2) var<uniform> params: Params;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let o = vec3<f32>(vec2<f32>(id.xy) + 0.5, 1.0);
    let q = vec3<f32>(dot(params.row0.xyz, o), dot(params.row1.xyz, o), dot(params.row2.xyz, o));
    let input = vec2<f32>(textureDimensions(src));
    let p = q.xy / q.z;
    if (q.z <= 1e-6 || any(p < vec2<f32>(-0.5)) || any(p > input + 0.5)) {
        finish(id.xy, vec4<f32>(0.0, 0.0, 0.0, 1.0), vec3<f32>(0.0));
        return;
    }
    let c = bicubic(p);
    finish(id.xy, vec4<f32>(c, 1.0), c);
}
