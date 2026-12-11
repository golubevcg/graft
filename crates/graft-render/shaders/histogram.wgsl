// The brightness histogram behind the Tone Curve: luminance^(1/2.2) (the curve's axis) in
// 64 bins, over every `stride`-th pixel each way. Each workgroup counts into its own bins,
// then adds them to the global ones. After the bins, two counts: samples clipped in the
// highlights (a channel an 8-bit screen shows as 255) and in the shadows (every channel 0),
// the same test as the viewer's clipping warning (display.wgsl).

struct Params {
    stride: u32,
    _a: u32,
    _b: u32,
    _c: u32,
}

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> bins: array<atomic<u32>, 66>;
@group(0) @binding(2) var<uniform> params: Params;

const LUMA: vec3<f32> = vec3<f32>(0.2627002, 0.6779981, 0.0593017);
const CLIP_HIGH: f32 = 0.991;
const CLIP_LOW: f32 = 0.00015;

var<workgroup> local: array<atomic<u32>, 64>;

@compute @workgroup_size(16, 16)
fn main(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
) {
    if (li < 64u) {
        atomicStore(&local[li], 0u);
    }
    workgroupBarrier();
    let size = textureDimensions(src);
    let p = id.xy * params.stride;
    if (p.x < size.x && p.y < size.y) {
        let c = textureLoad(src, p, 0).rgb;
        let l = pow(clamp(dot(c, LUMA), 0.0, 1.0), 1.0 / 2.2);
        atomicAdd(&local[min(u32(l * 64.0), 63u)], 1u);
        let top = max(c.r, max(c.g, c.b));
        if (top >= CLIP_HIGH) {
            atomicAdd(&bins[64], 1u);
        } else if (top <= CLIP_LOW) {
            atomicAdd(&bins[65], 1u);
        }
    }
    workgroupBarrier();
    if (li < 64u) {
        let n = atomicLoad(&local[li]);
        if (n > 0u) {
            atomicAdd(&bins[li], n);
        }
    }
}
