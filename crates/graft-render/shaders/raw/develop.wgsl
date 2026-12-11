// RAW development, last pass: camera RGB -> linear Rec.2020, upright.
//
// The camera matrix (white-balanced camera RGB -> Rec.2020, see colour.rs) and the DNG
// baseline exposure are applied, and the image is rotated to its upright orientation using
// dcraw's flip code: for an output pixel (row, col), bit 4 swaps them, bit 2 mirrors the row
// and bit 1 the column, giving the sensor pixel.

struct Params {
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
    gain: f32,
    flip: u32,
    _pad0: u32,
    _pad1: u32,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<uniform> params: Params;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let sensor = vec2<i32>(textureDimensions(src));
    var row = i32(id.y);
    var col = i32(id.x);
    if ((params.flip & 4u) != 0u) {
        let t = row;
        row = col;
        col = t;
    }
    if ((params.flip & 2u) != 0u) {
        row = sensor.y - 1 - row;
    }
    if ((params.flip & 1u) != 0u) {
        col = sensor.x - 1 - col;
    }
    let cam = textureLoad(src, vec2<i32>(col, row), 0).rgb;
    let rgb = vec3<f32>(dot(params.m0.xyz, cam), dot(params.m1.xyz, cam), dot(params.m2.xyz, cam));
    textureStore(dst, id.xy, vec4<f32>(rgb * params.gain, 1.0));
}
