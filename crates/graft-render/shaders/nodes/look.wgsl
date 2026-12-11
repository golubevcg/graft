// Look node, version 1. CPU reference: `maths::Look`.
//
// The tone curve from scene-linear light to the display range: a log-logistic sigmoid
// y = M · x^c / (x^c + K), fitted on the CPU so middle grey stays put, the white point reaches
// display white, and the slope at grey is the Contrast setting. Applied per channel, then the
// middle channel is put back at its original relative position between the other two, so hues
// hold while bright saturated colours roll off towards white. Output is 0..1, display-referred.

struct Params {
    m: f32,
    c: f32,
    k: f32,
    // 1: sigmoid; 0: values pass through unchanged.
    sigmoid: f32,
}

@group(0) @binding(2) var<uniform> params: Params;

fn curve(x: f32) -> f32 {
    if (x <= 0.0) {
        return 0.0;
    }
    let p = pow(x, params.c);
    return min(params.m * p / (p + params.k), 1.0);
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    if (params.sigmoid == 0.0) {
        textureStore(dst, id.xy, px);
        return;
    }
    let rgb = px.rgb;
    var out = vec3<f32>(curve(rgb.r), curve(rgb.g), curve(rgb.b));

    // Indices of the smallest, middle and largest input channel.
    var lo = 0u;
    var hi = 0u;
    for (var i = 1u; i < 3u; i++) {
        if (rgb[i] < rgb[lo]) {
            lo = i;
        }
        if (rgb[i] >= rgb[hi]) {
            hi = i;
        }
    }
    if (lo == hi) {
        hi = 2u;
        lo = 0u;
    }
    let mid = 3u - lo - hi;
    let span = rgb[hi] - rgb[lo];
    if (span > 1e-6) {
        let t = (rgb[mid] - rgb[lo]) / span;
        // Not `out[mid] =`: DirectX's compiler can't write to a computed component.
        let kept = out[lo] + t * (out[hi] - out[lo]);
        out = select(out, vec3<f32>(kept), vec3<u32>(mid) == vec3<u32>(0u, 1u, 2u));
    }
    finish(id.xy, px, out);
}
