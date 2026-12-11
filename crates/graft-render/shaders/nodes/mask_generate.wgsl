// A mask that makes one (a gradient, a luminance range), evaluated into a mask buffer when it
// starts a tree with filters or merges (see `mask_ops.wgsl`). The node's input is `src`.
// CPU reference: `maths::MaskPlan::evaluate`.

@group(0) @binding(6) var<storage, read_write> out_mask: array<u32>;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(src);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let input = textureLoad(src, id.xy, 0).rgb;
    let m = coverage_in(id.xy, input, vec2<f32>(size));
    out_mask[id.y * size.x + id.x] = u32(clamp(m, 0.0, 1.0) * 65535.0 + 0.5);
}
