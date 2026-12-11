// Crop node, version 2. CPU reference: `maths::CropNode`.
//
// Each output pixel reads the input at the affine map of its position (turn, then crop; see
// graft_core::crop_geometry), bicubic. Past the turned photo (Auto-crop off: empty corners)
// it is black.

struct Params {
    // Output pixel position → input pixel position.
    row0: vec4<f32>,
    row1: vec4<f32>,
}

@group(0) @binding(2) var<uniform> params: Params;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let o = vec2<f32>(id.xy) + 0.5;
    let p = vec2<f32>(dot(params.row0.xy, o) + params.row0.z, dot(params.row1.xy, o) + params.row1.z);
    let input = vec2<f32>(textureDimensions(src));
    if (any(p < vec2<f32>(-0.5)) || any(p > input + 0.5)) {
        finish(id.xy, vec4<f32>(0.0, 0.0, 0.0, 1.0), vec3<f32>(0.0));
        return;
    }
    let c = bicubic(p);
    finish(id.xy, vec4<f32>(c, 1.0), c);
}
