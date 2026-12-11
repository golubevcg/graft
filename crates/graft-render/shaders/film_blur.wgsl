// Film's wide blurs (halation, edge effects, bloom). CPU reference: `film::gauss`,
// `film::spread`.
//
// - `blur`: one direction of a Gaussian (taps to ±radius, edges clamped), on a level of the
//   source's box pyramid chosen so the sigma there is small.
// - `spread`: up to three blurred levels, read between texels and weighted, into one texture:
//   a sum of Gaussians (a wide, soft falloff).

struct Pass {
    // blur: x, y the direction, z sigma (texels), w the radius; spread: the three weights.
    a: vec4<f32>,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<uniform> pass_: Pass;
@group(0) @binding(5) var second: texture_2d<f32>;
@group(0) @binding(6) var third: texture_2d<f32>;

@compute @workgroup_size(16, 16)
fn blur(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let dir = vec2<i32>(pass_.a.xy);
    let sigma = pass_.a.z;
    let radius = i32(pass_.a.w);
    let last = vec2<i32>(textureDimensions(src)) - 1;
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var i = -radius; i <= radius; i++) {
        let w = exp(-f32(i * i) / (2.0 * sigma * sigma));
        sum += w * textureLoad(src, clamp(vec2<i32>(id.xy) + i * dir, vec2<i32>(0), last), 0);
        total += w;
    }
    textureStore(dst, id.xy, sum / total);
}

fn bilinear(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
    let dims = vec2<i32>(textureDimensions(t));
    let s = uv * vec2<f32>(dims) - 0.5;
    let i = floor(s);
    let f = s - i;
    let last = dims - 1;
    let i0 = clamp(vec2<i32>(i), vec2<i32>(0), last);
    let i1 = clamp(vec2<i32>(i) + 1, vec2<i32>(0), last);
    let a = textureLoad(t, i0, 0);
    let b = textureLoad(t, vec2<i32>(i1.x, i0.y), 0);
    let c = textureLoad(t, vec2<i32>(i0.x, i1.y), 0);
    let d = textureLoad(t, i1, 0);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

@compute @workgroup_size(16, 16)
fn spread(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
    let w = pass_.a;
    let sum = w.x * bilinear(src, uv) + w.y * bilinear(second, uv) + w.z * bilinear(third, uv);
    textureStore(dst, id.xy, sum);
}
