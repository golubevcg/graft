// Reformat node, version 1. CPU reference: `maths::ReformatNode`.
//
// Each output pixel reads the input around (o − offset)·inv_scale with a Catmull-Rom filter
// widened `support` times (a downscale averages every input pixel under it), held within the
// range of the nearest input pixels so edges don't overshoot. Padded, the pad colour fills
// past the photo, the photo's edge anti-aliased by how much of the pixel it covers.

struct Params {
    offset: vec2<f32>,
    inv_scale: f32,
    support: f32,
    pad: f32,
    pad_value: f32,
    extent: vec2<f32>,
}

@group(0) @binding(2) var<uniform> params: Params;

fn catmull_rom_weight(t: f32) -> f32 {
    let a = abs(t);
    if (a < 1.0) {
        return (1.5 * a - 2.5) * a * a + 1.0;
    }
    if (a < 2.0) {
        return ((-0.5 * a + 2.5) * a - 4.0) * a + 2.0;
    }
    return 0.0;
}

fn cover(o: f32, start: f32, extent: f32) -> f32 {
    return clamp(min(o + 0.5, start + extent) - max(o - 0.5, start), 0.0, 1.0);
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(dst);
    if (id.x >= size.x || id.y >= size.y) {
        return;
    }
    let o = vec2<f32>(id.xy) + 0.5;
    let p = (o - params.offset) * params.inv_scale;
    let f = params.support;
    let in_size = vec2<i32>(textureDimensions(src));
    let lo = vec2<i32>(floor(p - 2.0 * f));
    let hi = vec2<i32>(ceil(p + 2.0 * f));
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    var least = vec3<f32>(3.4e38);
    var most = vec3<f32>(-3.4e38);
    for (var iy = lo.y; iy <= hi.y; iy++) {
        let dy = f32(iy) + 0.5 - p.y;
        let wy = catmull_rom_weight(dy / f);
        if (wy == 0.0) {
            continue;
        }
        for (var ix = lo.x; ix <= hi.x; ix++) {
            let dx = f32(ix) + 0.5 - p.x;
            let wx = catmull_rom_weight(dx / f);
            if (wx == 0.0) {
                continue;
            }
            let q = clamp(vec2<i32>(ix, iy), vec2<i32>(0), in_size - 1);
            let c = textureLoad(src, q, 0).rgb;
            let w = wx * wy;
            total += w;
            sum += c * w;
            if (abs(dx) < f && abs(dy) < f) {
                least = min(least, c);
                most = max(most, c);
            }
        }
    }
    var c = clamp(sum / total, least, most);
    if (params.pad > 0.5) {
        let m = cover(o.x, params.offset.x, params.extent.x) * cover(o.y, params.offset.y, params.extent.y);
        c = vec3<f32>(params.pad_value) + (c - vec3<f32>(params.pad_value)) * m;
    }
    finish(id.xy, vec4<f32>(c, 1.0), c);
}
