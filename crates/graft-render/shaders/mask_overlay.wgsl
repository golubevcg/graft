// The selected mask over the viewed image (the viewer only, while a mask is selected): the
// image tinted where the mask is, so the photo stays in view while the mask is drawn. Never in
// renders, exports or the histogram. The mask comes in grey (`mask_view.wgsl`: `m^2.2`), on
// the image its node reads, which may be another size and place (a Crop, Border or Reformat
// between): each output pixel is mapped to it.

struct Params {
    // An output pixel's centre to the mask image's pixels: x' = dot(to_x.xyz, (x, y, 1)),
    // y' = dot(to_y.xyz, (x, y, 1)).
    to_x: vec4<f32>,
    to_y: vec4<f32>,
    // The tint (linear light) and how much of it at full coverage.
    tint: vec4<f32>,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(2) var<uniform> params: Params;
@group(0) @binding(5) var mask: texture_2d<f32>;

// The mask's coverage (0..1) at `p`, in its pixels (centres at +0.5): bilinear, 0 off its
// image.
fn coverage_at(p: vec2<f32>) -> f32 {
    let size = vec2<f32>(textureDimensions(mask));
    if (p.x < 0.0 || p.y < 0.0 || p.x > size.x || p.y > size.y) {
        return 0.0;
    }
    let last = vec2<i32>(textureDimensions(mask)) - 1;
    let q = p - 0.5;
    let i = vec2<i32>(floor(q));
    let f = q - floor(q);
    let a = textureLoad(mask, clamp(i, vec2<i32>(0), last), 0).r;
    let b = textureLoad(mask, clamp(i + vec2<i32>(1, 0), vec2<i32>(0), last), 0).r;
    let c = textureLoad(mask, clamp(i + vec2<i32>(0, 1), vec2<i32>(0), last), 0).r;
    let d = textureLoad(mask, clamp(i + vec2<i32>(1, 1), vec2<i32>(0), last), 0).r;
    let g = mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
    return pow(clamp(g, 0.0, 1.0), 1.0 / 2.2);
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let px = textureLoad(src, id.xy, 0);
    let o = vec3<f32>(vec2<f32>(id.xy) + 0.5, 1.0);
    let m = coverage_at(vec2<f32>(dot(params.to_x.xyz, o), dot(params.to_y.xyz, o)));
    let out = mix(px.rgb, params.tint.rgb, params.tint.w * m);
    textureStore(dst, id.xy, vec4<f32>(out, px.a));
}
