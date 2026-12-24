// Display transform: linear working image -> sRGB-encoded Rgba8Unorm viewer texture.
//
// Each display pixel covers the footprint [origin + p·step, origin + (p + 1)·step) of the source
// (in source texels). The source is the pyramid level nearest the zoom (see Renderer), so
// downscaling here is always by less than 2x:
// - step > 1: an exact area (box) filter over the footprint, in linear light, reading at most
//   3x3 texels. Combined with the 2x box pyramid, a 24 MP image shown at ~0.5 MP doesn't alias.
// - step <= 1 (zoomed past 1:1): bilinear sampling.
// Display pixels outside the image are transparent (the node canvas shows through), and pixels
// on its edge get partial alpha: straight, not premultiplied, as Slint takes a shared texture
// (premultiplied, the edge would show as a dark line on a white background).
//
// The output is Rgba8Unorm (not *Srgb) because storage textures can't be sRGB formats and
// because Slint's renderer composites in display-encoded values. So the encoding happens here.
// The working space is linear Rec.2020; the matrix takes it to the display's primaries and the
// curve table encodes for the display: sRGB, or the screen's ICC profile (see display.rs).
//
// The clipping warning (a viewer toggle, never part of the render or the export) paints pixels
// that show as pure white in some channel red, and those black in every channel blue. The
// thresholds are the histogram's (histogram.wgsl): what an 8-bit screen shows as 255 / 0. The
// frame a Border puts round the photo never counts as clipped, white or black as it may be.
//
// "Only the clipped" (Alt held on a white or black point's slider, as in Lightroom) shows the
// same pixels alone, channel by channel: the clipped highlights on black (white where every
// channel clips, else the colour of those that do), or the crushed shadows on white.

struct Params {
    // Source texel coordinate of the display texture's top-left corner.
    origin: vec2<f32>,
    // Source texels per display pixel.
    step: vec2<f32>,
    // Rows of working space -> display primaries.
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
    // x: show clipped highlights, y: crushed shadows (0 or 1); z: only the clipped highlights
    // (1) or only the crushed shadows (2).
    clip: vec4<u32>,
    // x: the split compare's divider (display px): left of it, `before` shows; < 0: none.
    split: vec4<f32>,
    // The photo inside its frame: left, top, right, bottom (source texels).
    photo: vec4<f32>,
}

const CLIP_HIGH: f32 = 0.991;
const CLIP_LOW: f32 = 0.00015;
const HIGH_COLOUR: vec3<f32> = vec3<f32>(0.93, 0.16, 0.13);
const LOW_COLOUR: vec3<f32> = vec3<f32>(0.16, 0.38, 0.95);

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;
@group(0) @binding(2) var dst: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(3) var<uniform> params: Params;

// The display's encoding curve per channel: 4096 samples over 0..1 each (R, G, B).
@group(0) @binding(4) var<storage, read> curve: array<f32>;
// The split compare's "before" (the same size and pyramid level as `src`; `src` when unused).
@group(0) @binding(5) var before: texture_2d<f32>;

const CURVE_SIZE: u32 = 4096u;

fn encode_channel(v: f32, channel: u32) -> f32 {
    let x = clamp(v, 0.0, 1.0) * f32(CURVE_SIZE - 1u);
    let i = min(u32(x), CURVE_SIZE - 2u);
    let f = x - f32(i);
    let base = channel * CURVE_SIZE;
    return mix(curve[base + i], curve[base + i + 1u], f);
}

fn encode(linear: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(encode_channel(linear.r, 0u), encode_channel(linear.g, 1u), encode_channel(linear.b, 2u));
}

// The display pixel `id`'s colour in `t`: its footprint's part inside the image, [c0, c1).
fn footprint(t: texture_2d<f32>, id: vec2<u32>, c0: vec2<f32>, c1: vec2<f32>) -> vec3<f32> {
    let src_size_i = vec2<i32>(textureDimensions(t));
    let src_size = vec2<f32>(src_size_i);
    var linear: vec3<f32>;
    if (params.step.x <= 1.0 && params.step.y <= 1.0) {
        let uv = (params.origin + (vec2<f32>(id) + 0.5) * params.step) / src_size;
        linear = textureSampleLevel(t, src_sampler, uv, 0.0).rgb;
    } else {
        let i0 = clamp(vec2<i32>(floor(c0)), vec2<i32>(0), src_size_i - 1);
        let i1 = clamp(vec2<i32>(ceil(c1)), i0 + 1, src_size_i);
        var acc = vec3<f32>(0.0);
        var weight_sum = 0.0;
        for (var y = i0.y; y < i1.y; y++) {
            let wy = min(c1.y, f32(y + 1)) - max(c0.y, f32(y));
            for (var x = i0.x; x < i1.x; x++) {
                let wx = min(c1.x, f32(x + 1)) - max(c0.x, f32(x));
                let w = max(wx, 0.0) * max(wy, 0.0);
                acc += textureLoad(t, vec2<i32>(x, y), 0).rgb * w;
                weight_sum += w;
            }
        }
        linear = acc / max(weight_sum, 1e-8);
    }
    return linear;
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let dst_size = textureDimensions(dst);
    if (id.x >= dst_size.x || id.y >= dst_size.y) {
        return;
    }
    let src_size_i = vec2<i32>(textureDimensions(src));
    let src_size = vec2<f32>(src_size_i);

    // Footprint of this display pixel, and its part inside the image.
    let f0 = params.origin + vec2<f32>(id.xy) * params.step;
    let f1 = f0 + params.step;
    let c0 = max(f0, vec2<f32>(0.0));
    let c1 = min(f1, src_size);
    if (c1.x <= c0.x || c1.y <= c0.y) {
        textureStore(dst, id.xy, vec4<f32>(0.0));
        return;
    }
    let coverage = (c1 - c0) / params.step;
    let alpha = clamp(coverage.x * coverage.y, 0.0, 1.0);

    var linear: vec3<f32>;
    if (params.split.x >= 0.0 && f32(id.x) < params.split.x) {
        linear = footprint(before, id.xy, c0, c1);
    } else {
        linear = footprint(src, id.xy, c0, c1);
    }
    let display = vec3<f32>(dot(params.m0.xyz, linear), dot(params.m1.xyz, linear), dot(params.m2.xyz, linear));
    var shown = encode(display);
    let top = max(linear.r, max(linear.g, linear.b));
    let photo = all(c0 >= params.photo.xy) && all(c1 <= params.photo.zw);
    if (photo && params.clip.x != 0u && top >= CLIP_HIGH) {
        shown = HIGH_COLOUR;
    } else if (photo && params.clip.y != 0u && top <= CLIP_LOW) {
        shown = LOW_COLOUR;
    }
    if (params.clip.z == 1u) {
        shown = select(vec3<f32>(0.0), vec3<f32>(1.0), vec3<bool>(photo) & (linear >= vec3<f32>(CLIP_HIGH)));
    } else if (params.clip.z == 2u) {
        shown = select(vec3<f32>(1.0), vec3<f32>(0.0), vec3<bool>(photo) & (linear <= vec3<f32>(CLIP_LOW)));
    }
    textureStore(dst, id.xy, vec4<f32>(shown, alpha));
}
