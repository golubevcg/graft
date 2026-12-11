// Bicubic (Catmull-Rom) sampling of `src`, limited to the range of the four nearest texels so
// edges don't ring (Lens, Crop). CPU reference: `maths::bicubic`.

fn catmull_rom(f: f32) -> vec4<f32> {
    return vec4<f32>(
        f * (-0.5 + f * (1.0 - 0.5 * f)),
        1.0 + f * f * (-2.5 + 1.5 * f),
        f * (0.5 + f * (2.0 - 1.5 * f)),
        f * f * (-0.5 + 0.5 * f),
    );
}

fn bicubic(p: vec2<f32>) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(src));
    let t = p - 0.5;
    let i = floor(t);
    let wx = catmull_rom(t.x - i.x);
    let wy = catmull_rom(t.y - i.y);
    var sum = vec3<f32>(0.0);
    var lo = vec3<f32>(3.0e38);
    var hi = vec3<f32>(-3.0e38);
    for (var dy = 0; dy < 4; dy++) {
        for (var dx = 0; dx < 4; dx++) {
            let q = clamp(vec2<i32>(i) + vec2<i32>(dx - 1, dy - 1), vec2<i32>(0), size - 1);
            let c = textureLoad(src, q, 0).rgb;
            sum += c * wx[dx] * wy[dy];
            if (dx >= 1 && dx <= 2 && dy >= 1 && dy <= 2) {
                lo = min(lo, c);
                hi = max(hi, c);
            }
        }
    }
    return clamp(sum, lo, hi);
}
