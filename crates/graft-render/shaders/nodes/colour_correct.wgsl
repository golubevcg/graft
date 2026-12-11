// Colour Correct node, version 1. CPU reference: `maths::ColourCorrect`.
//
// Nuke's ColorCorrect. Each range (0 master, 1 shadows, 2 midtones, 3 highlights) applies
// saturation around luminance, contrast (a power around middle grey, positive values),
// gamma (positive values), gain and offset. The master applies first; the three ranges then
// mix by the input's luminance (shadows fade out by 0.09, highlights fade in from 0.5 to 1,
// midtones are the rest).

struct Params {
    saturation: vec4<f32>,
    contrast: vec4<f32>,
    inv_gamma: vec4<f32>,
    gain: vec4<f32>,
    offset: vec4<f32>,
}

@group(0) @binding(2) var<uniform> params: Params;

const SHADOWS_END: f32 = 0.09;
const HIGHLIGHTS_START: f32 = 0.5;
const HIGHLIGHTS_END: f32 = 1.0;

fn positive_pow(c: vec3<f32>, e: f32) -> vec3<f32> {
    return select(c, pow(max(c, vec3<f32>(1e-30)), vec3<f32>(e)), c > vec3<f32>(0.0));
}

fn correct(c_in: vec3<f32>, r: u32) -> vec3<f32> {
    let y = luma(c_in);
    var c = vec3<f32>(y) + (c_in - vec3<f32>(y)) * params.saturation[r];
    let contrast = params.contrast[r];
    if (contrast != 1.0) {
        c = select(c, GREY * pow(max(c, vec3<f32>(1e-30)) / GREY, vec3<f32>(contrast)), c > vec3<f32>(0.0));
    }
    let inv_gamma = params.inv_gamma[r];
    if (inv_gamma != 1.0) {
        c = positive_pow(c, inv_gamma);
    }
    return c * params.gain[r] + params.offset[r];
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    let l = luma(px.rgb);
    let x = correct(px.rgb, 0u);
    let s = 1.0 - smoothstep(0.0, SHADOWS_END, l);
    let h = smoothstep(HIGHLIGHTS_START, HIGHLIGHTS_END, l);
    let m = max(1.0 - s - h, 0.0);
    let out = s * correct(x, 1u) + m * correct(x, 2u) + h * correct(x, 3u);
    finish(id.xy, px, out);
}
