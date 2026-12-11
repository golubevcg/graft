// Clarity node, version 1 (Texture, Clarity, Dehaze). CPU reference: `maths::ClarityNode`.
//
// Texture and Clarity raise (or lower) local contrast in stops: the pixel's log luminance
// against a blur of it, fine (Texture: about 0.15% of the short side) or coarse (Clarity:
// about 1%, weighted to midtones), at most 1 and 2 stops. Dehaze takes off a veil, the local
// minimum colour of a wide blur (about 4%), keeping local brightness; negative, adds one.

struct Params {
    texture: f32,
    clarity: f32,
    dehaze: f32,
    _pad: f32,
    // Pyramid levels for each.
    texture_level: f32,
    clarity_level: f32,
    dehaze_level: f32,
    _pad2: f32,
}

@group(0) @binding(2) var<uniform> params: Params;

const EPS: f32 = 1e-5;
const MID_SPAN: f32 = 2.5;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    let p = vec2<f32>(id.xy) + 0.5;
    let y = luma(px.rgb);
    var c = px.rgb;
    if (y > EPS) {
        let l0 = log2(y);
        var l = l0;
        if (params.texture != 0.0) {
            let d = l0 - log2(max(luma(coarse(u32(params.texture_level), p).rgb), EPS));
            l += params.texture * clamp(d, -1.0, 1.0);
        }
        if (params.clarity != 0.0) {
            let d = l0 - log2(max(luma(coarse(u32(params.clarity_level), p).rgb), EPS));
            let t = (l0 - log2(GREY)) / MID_SPAN;
            l += params.clarity * exp(-0.5 * t * t) * clamp(d, -2.0, 2.0);
        }
        c = c * exp2(l - l0);
    }
    if (params.dehaze != 0.0) {
        let b = coarse(u32(params.dehaze_level), p).rgb;
        let yl = luma(b);
        if (params.dehaze > 0.0 && yl > EPS) {
            let veil = min(params.dehaze * 0.9 * max(min(b.r, min(b.g, b.b)), 0.0), 0.8 * yl);
            c = max(c - vec3<f32>(veil), vec3<f32>(0.0)) * (yl / (yl - veil));
        } else if (params.dehaze < 0.0) {
            c = mix(c, vec3<f32>(yl * 1.15), -params.dehaze * 0.6);
        }
    }
    finish(id.xy, px, c);
}
