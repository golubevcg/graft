// RAW development for data that is already full colour (linear DNG, sRAW): normalise and
// white-balance each channel, and rebuild clipped channels by inpaint opposed, as pass 1 does
// for a mosaic (see highlights.wgsl). Output: camera RGB.

struct Params {
    wb: vec4<f32>,
    chroma: vec4<f32>,
    white: f32,
    clip: f32,
    reconstruct: u32,
    _pad: u32,
}

@group(0) @binding(0) var raw: texture_2d<u32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<uniform> params: Params;
// Black level per channel in black[0..3].
@group(0) @binding(4) var<storage, read> black: array<f32, 36>;

fn value(p: vec2<i32>) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(raw));
    let q = clamp(p, vec2<i32>(0), size - 1);
    let v = vec3<f32>(textureLoad(raw, q, 0).rgb);
    let b = vec3<f32>(black[0], black[1], black[2]);
    return max((v - b) / (vec3<f32>(params.white) - b), vec3<f32>(0.0)) * params.wb.rgb;
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let p = vec2<i32>(id.xy);
    var v = value(p);
    let clip = params.clip * params.wb.rgb;
    if (params.reconstruct == 0u) {
        v = min(v, vec3<f32>(min(params.wb.r, min(params.wb.g, params.wb.b))));
    } else if (any(v >= clip)) {
        var sum = vec3<f32>(0.0);
        for (var dy = -1; dy <= 1; dy++) {
            for (var dx = -1; dx <= 1; dx++) {
                sum += value(p + vec2<i32>(dx, dy));
            }
        }
        let root = pow(sum / 9.0, vec3<f32>(1.0 / 3.0));
        let opposed = vec3<f32>(0.5 * (root.g + root.b), 0.5 * (root.r + root.b), 0.5 * (root.r + root.g));
        let rebuilt = max(v, opposed * opposed * opposed + params.chroma.rgb);
        v = select(v, rebuilt, v >= clip);
    }
    textureStore(dst, id.xy, vec4<f32>(v, 1.0));
}
