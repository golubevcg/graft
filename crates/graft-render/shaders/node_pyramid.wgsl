// One level of a node input's pyramid: the exact 2 × 2 box average of the level above (the
// last row or column of an odd size is left out), by texel loads so the CPU reference
// (`maths::box_pyramid`) matches it exactly.

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let last = vec2<i32>(textureDimensions(src)) - 1;
    let p = vec2<i32>(id.xy) * 2;
    let sum = textureLoad(src, min(p, last), 0)
        + textureLoad(src, min(p + vec2<i32>(1, 0), last), 0)
        + textureLoad(src, min(p + vec2<i32>(0, 1), last), 0)
        + textureLoad(src, min(p + vec2<i32>(1, 1), last), 0);
    textureStore(dst, id.xy, sum * 0.25);
}
