// Colour bands, shared by the Colour Mixer and Black & White. Their `params` start with the
// chroma frame and the eight band centres (see maths::ChromaFrame):
//   e1, e2: vec4<f32> (xyz), centres: array<vec4<f32>, 2> (angles, ascending from red at 0).

const TAU: f32 = 6.2831853;

// The chroma of `c` (its difference from grey of the same luminance) in the frame.
fn chroma(c: vec3<f32>) -> vec2<f32> {
    let d = c - vec3<f32>(luma(c));
    return vec2<f32>(dot(d, params.e1.xyz), dot(d, params.e2.xyz));
}

fn centre(i: u32) -> f32 {
    return params.centres[i / 4u][i % 4u];
}

// The band at or below `angle` (radians) and how far towards the next, smoothed: (index, t).
fn band(angle_in: f32) -> vec2<f32> {
    var angle = angle_in;
    if (angle < 0.0) {
        angle += TAU;
    }
    var i = 7u;
    for (var k = 0u; k < 7u; k++) {
        if (angle >= centre(k) && angle < centre(k + 1u)) {
            i = k;
        }
    }
    var hi = TAU;
    if (i < 7u) {
        hi = centre(i + 1u);
    }
    return vec2<f32>(f32(i), smoothstep(0.0, 1.0, (angle - centre(i)) / (hi - centre(i))));
}

// Chroma (relative to luminance) at which a colour counts fully: greys aren't touched.
const FULL_CHROMA: f32 = 0.25;

fn chroma_weight(chroma: f32, y: f32) -> f32 {
    return smoothstep(0.0, FULL_CHROMA, chroma / max(y, 1e-4));
}
