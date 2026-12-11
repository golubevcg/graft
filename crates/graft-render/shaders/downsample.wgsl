// One pyramid step: level N -> level N+1 at half size, in linear light.
//
// Each output pixel centre maps to the shared corner of a 2x2 block in the source, so a single
// bilinear tap returns the exact 2x2 box average (for odd sizes it is a close approximation).
// Neighbouring threads read neighbouring texels, so the reads coalesce perfectly.

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;
@group(0) @binding(2) var dst: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
    textureStore(dst, id.xy, textureSampleLevel(src, src_sampler, uv, 0.0));
}
