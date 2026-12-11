// The node input's pyramid (built just before the node runs: `shaders/node_pyramid.wgsl`),
// mip k − 1 holding level k (half size per level). `coarse` reads a level as a smooth blur:
// bilinear, then a 3 × 3 tent of those a texel apart (by loads, as `maths::coarse`).

@group(0) @binding(5) var pyramid: texture_2d<f32>;

fn level_texel(level: u32, q: vec2<i32>) -> vec4<f32> {
    let last = vec2<i32>(textureDimensions(pyramid, level - 1u)) - 1;
    return textureLoad(pyramid, clamp(q, vec2<i32>(0), last), level - 1u);
}

// Level `level` at input position `p` (input pixels, centres at +0.5), bilinear.
fn level_bilinear(level: u32, p: vec2<f32>) -> vec4<f32> {
    let q = p / f32(1u << level) - 0.5;
    let i = floor(q);
    let f = q - i;
    let c = vec2<i32>(i);
    let top = mix(level_texel(level, c), level_texel(level, c + vec2<i32>(1, 0)), f.x);
    let bottom = mix(level_texel(level, c + vec2<i32>(0, 1)), level_texel(level, c + vec2<i32>(1, 1)), f.x);
    return mix(top, bottom, f.y);
}

fn coarse(level: u32, p: vec2<f32>) -> vec4<f32> {
    let step = f32(1u << level);
    var sum = vec4<f32>(0.0);
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let w = f32(2 - abs(i)) * f32(2 - abs(j));
            sum += w * level_bilinear(level, p + vec2<f32>(f32(i), f32(j)) * step);
        }
    }
    return sum / 16.0;
}
