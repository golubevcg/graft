// Label node, version 1. CPU reference: `maths::LabelNode`.
//
// The text's coverage (rasterised on the CPU at this image's size: `text.rs`) laid over the
// image in the label's colour and opacity. Outside the text's box the image passes through.

struct Params {
    // Linear colour, and the opacity (0..1).
    colour: vec4<f32>,
    // The coverage's box in the image: x, y, width, height (pixels; 0 wide: none).
    area: vec4<f32>,
}

@group(0) @binding(2) var<uniform> params: Params;
// Coverage 0..1 over the box (R8).
@group(0) @binding(5) var text: texture_2d<f32>;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    let q = vec2<i32>(id.xy) - vec2<i32>(params.area.xy);
    var a = 0.0;
    if (all(q >= vec2<i32>(0)) && all(q < vec2<i32>(params.area.zw))) {
        a = textureLoad(text, q, 0).r * params.colour.a;
    }
    finish(id.xy, px, mix(px.rgb, params.colour.rgb, a));
}
