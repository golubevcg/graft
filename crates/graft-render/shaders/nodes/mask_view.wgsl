// A mask, shown in grey on the image its node reads (the eye on a mask node). CPU reference:
// `maths::mask_view`. The grey is `m^2.2` in linear light so the screen shows level `m`.

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    let g = pow(coverage(id.xy, px.rgb), 2.2);
    textureStore(dst, id.xy, vec4<f32>(g, g, g, 1.0));
}
