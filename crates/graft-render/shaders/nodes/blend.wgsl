// Blend node, version 1. CPU reference: `maths::Blend`.
//
// Mixes the image (its input, `src`) with a branch merged back in (its second input, `other`):
// out = src + (other − src) · mix. A branch of another size (one that cropped) is stretched
// over the image, read bilinearly.

struct Params {
    mix: f32,
}

@group(0) @binding(2) var<uniform> params: Params;
@group(0) @binding(5) var other: texture_2d<f32>;

// `other` at `p`, in its pixels (centres at +0.5), bilinear and clamped to its edges.
fn other_at(p: vec2<f32>) -> vec4<f32> {
    let last = vec2<i32>(textureDimensions(other)) - 1;
    let q = p - 0.5;
    let i = vec2<i32>(floor(q));
    let f = q - floor(q);
    let a = textureLoad(other, clamp(i, vec2<i32>(0), last), 0);
    let b = textureLoad(other, clamp(i + vec2<i32>(1, 0), vec2<i32>(0), last), 0);
    let c = textureLoad(other, clamp(i + vec2<i32>(0, 1), vec2<i32>(0), last), 0);
    let d = textureLoad(other, clamp(i + vec2<i32>(1, 1), vec2<i32>(0), last), 0);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    let osize = textureDimensions(other);
    var b: vec4<f32>;
    if (osize.x == size.x && osize.y == size.y) {
        b = textureLoad(other, id.xy, 0);
    } else {
        b = other_at((vec2<f32>(id.xy) + 0.5) * vec2<f32>(osize) / vec2<f32>(size));
    }
    finish(id.xy, px, px.rgb + (b.rgb - px.rgb) * params.mix);
}
