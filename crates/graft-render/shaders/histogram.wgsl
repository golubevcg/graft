// The histograms: luminance^(1/2.2) (the Tone Curve's axis) in 64 bins, over every `stride`-th
// pixel each way; then two counts, samples clipped in the highlights (a channel an 8-bit screen
// shows as 255) and in the shadows (every channel 0), the same test as the viewer's clipping
// warning (display.wgsl); then red, green and blue, 64 bins each on the same axis (the viewed
// image's histogram). Each workgroup counts into its own bins, then adds them to the global
// ones. Only pixels in `photo` count: not the frame a Border puts round it.

struct Params {
    stride: u32,
    _a: u32,
    _b: u32,
    _c: u32,
    // Left, top, right, bottom (texels; the last two past the end).
    photo: vec4<u32>,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> bins: array<atomic<u32>, 258>;
@group(0) @binding(2) var<uniform> params: Params;

const LUMA: vec3<f32> = vec3<f32>(0.2627002, 0.6779981, 0.0593017);
const CLIP_HIGH: f32 = 0.991;
const CLIP_LOW: f32 = 0.00015;

// Luminance, red, green, blue: one bin for each invocation to clear and to add up.
var<workgroup> local: array<atomic<u32>, 256>;

@compute @workgroup_size(16, 16)
fn main(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
) {
    atomicStore(&local[li], 0u);
    workgroupBarrier();
    let size = textureDimensions(src);
    let p = id.xy * params.stride;
    if (p.x < size.x && p.y < size.y && all(p >= params.photo.xy) && all(p < params.photo.zw)) {
        let c = textureLoad(src, p, 0).rgb;
        let v = pow(clamp(vec4<f32>(dot(c, LUMA), c), vec4<f32>(0.0), vec4<f32>(1.0)), vec4<f32>(1.0 / 2.2));
        let bin = min(vec4<u32>(v * 64.0), vec4<u32>(63u));
        atomicAdd(&local[bin.x], 1u);
        atomicAdd(&local[64u + bin.y], 1u);
        atomicAdd(&local[128u + bin.z], 1u);
        atomicAdd(&local[192u + bin.w], 1u);
        let top = max(c.r, max(c.g, c.b));
        if (top >= CLIP_HIGH) {
            atomicAdd(&bins[64], 1u);
        } else if (top <= CLIP_LOW) {
            atomicAdd(&bins[65], 1u);
        }
    }
    workgroupBarrier();
    let n = atomicLoad(&local[li]);
    if (n > 0u) {
        // The channels come after the two clipped counts.
        atomicAdd(&bins[select(li + 2u, li, li < 64u)], n);
    }
}
