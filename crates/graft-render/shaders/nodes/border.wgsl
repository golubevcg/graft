// Border node, version 2. CPU reference: `maths::Border`.
//
// Extends the canvas: the output is larger than the input by the border on each side (each its
// own size: `graft_core::border_widths`), and the photo is copied 1:1 (never resampled) after
// the left and top ones.
// The colour is linear: 0 or 1, which is display black / white while Tone / Look is identity,
// or a warm white (see docs/ARCHITECTURE.md, "Display-defined colours").

struct Params {
    // Border widths in pixels (whole numbers).
    left: f32,
    top: f32,
    _pad: vec2<f32>,
    // The border's colour, linear, in the working space.
    colour: vec3<f32>,
}

@group(0) @binding(2) var<uniform> params: Params;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let src_size = vec2<i32>(textureDimensions(src));
    let p = vec2<i32>(id.xy) - vec2<i32>(i32(params.left), i32(params.top));
    if (all(p >= vec2<i32>(0)) && all(p < src_size)) {
        textureStore(dst, id.xy, textureLoad(src, p, 0));
    } else {
        finish(id.xy, vec4<f32>(1.0), params.colour);
    }
}
