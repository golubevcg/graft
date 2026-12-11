// Ingest: a decoded photo -> the linear Rec.2020 working image (RGBA16F).
//
// The source is either an Rgba8UnormSrgb texture (the sampler decodes sRGB to linear in
// hardware, and the matrix takes sRGB primaries to Rec.2020) or a linear half-float texture
// already in the working space (identity matrix). Bilinear filtering happens in linear light;
// when the working image has the source's size every sample lands on a texel centre, so this is
// an exact conversion. (Benchmarks use the resampling to upscale small photos to 24 MP.)

struct Params {
    // Rows of the 3 × 3 matrix to the working space.
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;
@group(0) @binding(2) var dst: texture_storage_2d<rgba16float, write>;
@group(0) @binding(3) var<uniform> params: Params;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
    let c = textureSampleLevel(src, src_sampler, uv, 0.0).rgb;
    let rgb = vec3<f32>(dot(params.m0.xyz, c), dot(params.m1.xyz, c), dot(params.m2.xyz, c));
    textureStore(dst, id.xy, vec4<f32>(rgb, 1.0));
}
