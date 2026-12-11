// Colour Grading node, version 1. CPU reference: `maths::ColourGrading`.
//
// Shadows, midtones and highlights each get a tint (chroma added in proportion to luminance,
// so luminance doesn't change). The regions are weights over stops from middle grey: shadows
// below −1.5, highlights above +1.5 (moved by Balance), blended over `width` stops.

struct Params {
    shadows: vec4<f32>,
    midtones: vec4<f32>,
    highlights: vec4<f32>,
    balance: f32,
    width: f32,
    split: f32,
    _pad: f32,
}

@group(0) @binding(2) var<uniform> params: Params;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    let y = luma(px.rgb);
    if (!(y > 0.0)) {
        finish(id.xy, px, px.rgb);
        return;
    }
    let x = log2(y / GREY) - params.balance;
    let h = params.width * 0.5;
    let ws = 1.0 - smoothstep(-h, h, x + params.split);
    let wh = smoothstep(-h, h, x - params.split);
    let wm = max(1.0 - ws - wh, 0.0);
    let tint = ws * params.shadows.xyz + wm * params.midtones.xyz + wh * params.highlights.xyz;
    finish(id.xy, px, px.rgb + y * tint);
}
