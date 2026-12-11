// Exposure node, version 1. CPU reference: `maths::Exposure`.
//
// 1. Exposure: multiply by 2^ev.
// 2. Whites: a highlight-weighted gain of up to ±1 stop. The weight rises smoothly (in stops)
//    from 0 at middle grey to 1 at linear 1.0, so midtones and shadows don't move.
// 3. Blacks: moves the black point by up to ±0.02 linear (about sRGB 39/255), keeping 1.0 fixed.
//    Negative values crush the shadows to black, positive ones lift them.

struct Params {
    // 2^ev.
    gain: f32,
    // New black point in linear light (−0.02..0.02).
    black: f32,
    // Gain at and above linear 1.0, in stops (−1..1).
    whites_stops: f32,
    _pad: f32,
}

@group(0) @binding(2) var<uniform> params: Params;

// log2(1 / GREY): stops from middle grey to linear 1.0.
const WHITE_SPAN: f32 = 2.4739312;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    var c = px.rgb * params.gain;
    let y = luma(c);
    if (y > 0.0) {
        let w = smoothstep(0.0, WHITE_SPAN, log2(y / GREY));
        c *= exp2(params.whites_stops * w);
    }
    c = (c - vec3<f32>(params.black)) / (1.0 - params.black);
    finish(id.xy, px, c);
}
