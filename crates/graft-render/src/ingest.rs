//! Getting a decoded photo onto the GPU as the linear Rec.2020 working image (plus its 2×
//! pyramid). RAW sensor data is developed here: see `shaders/raw/`.

use graft_raw::Layout;
use wgpu::util::DeviceExt;

use crate::colour;
use crate::kernel::{
    Kernel, extent, level_size, level_view, pyramid_levels, sampler_entry, tex_entry, view,
    working_texture,
};
use crate::source::{Pixels, RawSource, SourceImage};

/// Matrix uniform: three padded rows.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct MatrixUniform {
    rows: [[f32; 4]; 3],
}

/// See `shaders/raw/highlights.wgsl` and `rgb.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct RawUniform {
    wb: [f32; 4],
    chroma: [f32; 4],
    white: f32,
    clip: f32,
    reconstruct: u32,
    _pad: u32,
}

/// See `shaders/raw/develop.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct DevelopUniform {
    rows: [[f32; 4]; 3],
    gain: f32,
    flip: u32,
    _pad: [u32; 2],
}

/// Uploads and converts `source` into a `working_size` linear Rec.2020 texture with a full
/// pyramid, and submits the work.
pub(crate) fn ingest(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    sampler: &wgpu::Sampler,
    downsample: &Kernel,
    source: &SourceImage,
    working_size: (u32, u32),
) -> wgpu::Texture {
    let levels = pyramid_levels(working_size);
    let working = working_texture(device, "source", working_size, levels);
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        // Keep temporary textures alive until the encoder is submitted.
        let mut keep = Vec::new();
        // What to resample into the working image (None: already developed into it).
        let resample: Option<(wgpu::Texture, colour::Mat3)> = match &source.pixels {
            Pixels::Srgb8(rgba) => Some((
                upload(
                    device,
                    queue,
                    (source.width, source.height),
                    wgpu::TextureFormat::Rgba8UnormSrgb,
                    rgba,
                ),
                colour::srgb_to_rec2020(),
            )),
            Pixels::Linear(rgba) => Some((
                upload(
                    device,
                    queue,
                    (source.width, source.height),
                    wgpu::TextureFormat::Rgba16Float,
                    bytemuck::cast_slice(rgba),
                ),
                colour::IDENTITY,
            )),
            Pixels::Raw(raw) => {
                let direct = working_size == (source.width, source.height);
                develop(device, queue, &mut pass, &mut keep, raw, &working, direct)
                    .map(|t| (t, colour::IDENTITY))
            }
        };
        if let Some((texture, matrix)) = resample {
            let ingest = Kernel::new(device, "ingest", include_str!("../shaders/ingest.wgsl"));
            let params = uniform(
                device,
                &MatrixUniform {
                    rows: colour::to_rows(&matrix),
                },
            );
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ingest"),
                layout: &ingest.layout,
                entries: &[
                    tex_entry(0, &view(&texture)),
                    sampler_entry(1, sampler),
                    tex_entry(2, &level_view(&working, 0)),
                    buffer_entry(3, &params),
                ],
            });
            ingest.dispatch(&mut pass, &bind, working_size);
            keep.push(texture);
        }
        for level in 1..levels {
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("source pyramid"),
                layout: &downsample.layout,
                entries: &[
                    tex_entry(0, &level_view(&working, level - 1)),
                    sampler_entry(1, sampler),
                    tex_entry(2, &level_view(&working, level)),
                ],
            });
            downsample.dispatch(&mut pass, &bind, level_size(working_size, level));
        }
        drop(pass);
        crate::gpu::submit(queue, encoder.finish());
        drop(keep);
    }
    working
}

/// Develops RAW sensor data. Writes the upright Rec.2020 image straight into level 0 of
/// `working` when `direct` (same size) and returns `None`; otherwise returns it as a new
/// texture to be resampled.
fn develop(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pass: &mut wgpu::ComputePass<'_>,
    keep: &mut Vec<wgpu::Texture>,
    source: &RawSource,
    working: &wgpu::Texture,
    direct: bool,
) -> Option<wgpu::Texture> {
    let raw = &source.raw;
    let sensor = (raw.width, raw.height);
    let flat = |m: &[[f32; 6]; 6]| -> Vec<f32> { m.iter().flatten().copied().collect() };
    let black = storage(device, bytemuck::cast_slice(&flat(&raw.black)));
    let chroma = source.chroma.unwrap_or([0.0; 3]);
    let params = uniform(
        device,
        &RawUniform {
            wb: [raw.as_shot[0], raw.as_shot[1], raw.as_shot[2], 1.0],
            chroma: [chroma[0], chroma[1], chroma[2], 0.0],
            white: raw.white,
            clip: crate::highlights::CLIP,
            // Always on: where nothing clips it changes nothing (and keeps red and blue above
            // green's saturation, which plain clipping would cut).
            reconstruct: 1,
            _pad: 0,
        },
    );

    // Demosaiced on the CPU (X-Trans): straight to camera RGB.
    if let Some(rgba) = source.demosaiced.as_deref() {
        let data = upload(
            device,
            queue,
            sensor,
            wgpu::TextureFormat::Rgba16Float,
            bytemuck::cast_slice(rgba),
        );
        let target = if direct {
            None
        } else {
            Some(working_texture(device, "developed", raw.oriented_size(), 1))
        };
        develop_pass(device, pass, source, &data, target.as_ref(), working);
        keep.push(data);
        return target;
    }
    // Camera RGB, and before that the normalised mosaic (pass 1's output, read by pass 2).
    let camera = working_texture(device, "camera rgb", sensor, 1);
    match raw.layout {
        Layout::Mosaic { pattern, xtrans } => {
            let mosaic = upload(
                device,
                queue,
                sensor,
                wgpu::TextureFormat::R16Uint,
                bytemuck::cast_slice(&raw.data),
            );
            let pattern: Vec<u32> = pattern.iter().flatten().map(|v| *v as u32).collect();
            let pattern = storage(device, bytemuck::cast_slice(&pattern));
            let green = working_texture(device, "mosaic + green", sensor, 1);

            let kernel = Kernel::new(
                device,
                "raw highlights",
                include_str!("../shaders/raw/highlights.wgsl"),
            );
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("raw highlights"),
                layout: &kernel.layout,
                entries: &[
                    tex_entry(0, &view(&mosaic)),
                    tex_entry(1, &view(&camera)),
                    buffer_entry(2, &params),
                    buffer_entry(3, &pattern),
                    buffer_entry(4, &black),
                ],
            });
            kernel.dispatch(pass, &bind, sensor);

            let flags = uniform(device, &[xtrans as u32, 0, 0, 0]);
            let kernel = Kernel::new(
                device,
                "raw green",
                include_str!("../shaders/raw/green.wgsl"),
            );
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("raw green"),
                layout: &kernel.layout,
                entries: &[
                    tex_entry(0, &view(&camera)),
                    tex_entry(1, &view(&green)),
                    buffer_entry(2, &flags),
                    buffer_entry(3, &pattern),
                ],
            });
            kernel.dispatch(pass, &bind, sensor);

            let radius = uniform(device, &[if xtrans { 2i32 } else { 1 }, 0, 0, 0]);
            let kernel = Kernel::new(
                device,
                "raw colour",
                include_str!("../shaders/raw/colour.wgsl"),
            );
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("raw colour"),
                layout: &kernel.layout,
                entries: &[
                    tex_entry(0, &view(&green)),
                    tex_entry(1, &view(&camera)),
                    buffer_entry(2, &radius),
                    buffer_entry(3, &pattern),
                ],
            });
            kernel.dispatch(pass, &bind, sensor);
            keep.extend([mosaic, green]);
        }
        Layout::Rgb => {
            // Pad RGB to RGBA for the upload.
            let rgba: Vec<u16> = raw
                .data
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2], 0])
                .collect();
            let data = upload(
                device,
                queue,
                sensor,
                wgpu::TextureFormat::Rgba16Uint,
                bytemuck::cast_slice(&rgba),
            );
            let kernel = Kernel::new(device, "raw rgb", include_str!("../shaders/raw/rgb.wgsl"));
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("raw rgb"),
                layout: &kernel.layout,
                entries: &[
                    tex_entry(0, &view(&data)),
                    tex_entry(1, &view(&camera)),
                    buffer_entry(2, &params),
                    buffer_entry(4, &black),
                ],
            });
            kernel.dispatch(pass, &bind, sensor);
            keep.push(data);
        }
    }

    let upright = raw.oriented_size();
    let target = if direct {
        None
    } else {
        Some(working_texture(device, "developed", upright, 1))
    };
    develop_pass(device, pass, source, &camera, target.as_ref(), working);
    keep.push(camera);
    target
}

/// The last pass: camera RGB → upright Rec.2020, into `target` or level 0 of `working`.
fn develop_pass(
    device: &wgpu::Device,
    pass: &mut wgpu::ComputePass<'_>,
    source: &RawSource,
    camera: &wgpu::Texture,
    target: Option<&wgpu::Texture>,
    working: &wgpu::Texture,
) {
    let raw = &source.raw;
    let upright = raw.oriented_size();
    let develop_params = uniform(
        device,
        &DevelopUniform {
            rows: colour::to_rows(&source.to_working),
            gain: source.gain,
            flip: raw.flip.max(0) as u32,
            _pad: [0; 2],
        },
    );
    let kernel = Kernel::new(
        device,
        "raw develop",
        include_str!("../shaders/raw/develop.wgsl"),
    );
    let output = match target {
        Some(t) => view(t),
        None => level_view(working, 0),
    };
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("raw develop"),
        layout: &kernel.layout,
        entries: &[
            tex_entry(0, &view(camera)),
            tex_entry(1, &output),
            buffer_entry(2, &develop_params),
        ],
    });
    kernel.dispatch(pass, &bind, upright);
}

fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: (u32, u32),
    format: wgpu::TextureFormat,
    data: &[u8],
) -> wgpu::Texture {
    device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some("source upload"),
            size: extent(size.0, size.1),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        data,
    )
}

fn uniform<T: bytemuck::Pod>(device: &wgpu::Device, value: &T) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("ingest params"),
        contents: bytemuck::bytes_of(value),
        usage: wgpu::BufferUsages::UNIFORM,
    })
}

fn storage(device: &wgpu::Device, bytes: &[u8]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("ingest table"),
        contents: bytes,
        usage: wgpu::BufferUsages::STORAGE,
    })
}

fn buffer_entry(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
}
