//! Compute pipeline and texture helpers.

/// Linear working format for the photo and every node output (see docs/ARCHITECTURE.md).
pub const WORKING_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Format of the viewer texture. Slint imports only `Rgba8Unorm` / `Rgba8UnormSrgb`, and only
/// the non-sRGB one can be a compute storage target.
pub const DISPLAY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

const WORKGROUP: u32 = 16;

pub(crate) struct Kernel {
    pub pipeline: wgpu::ComputePipeline,
    pub layout: wgpu::BindGroupLayout,
}

impl Kernel {
    pub fn new(device: &wgpu::Device, label: &str, wgsl: &str) -> Self {
        Self::with_entry(device, label, wgsl, "main")
    }

    /// A kernel from entry point `entry` of `wgsl`.
    pub fn with_entry(device: &wgpu::Device, label: &str, wgsl: &str, entry: &str) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(wgsl.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(label),
            layout: None,
            module: &module,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            cache: None,
        });
        let layout = pipeline.get_bind_group_layout(0);
        Self { pipeline, layout }
    }

    pub fn dispatch(
        &self,
        pass: &mut wgpu::ComputePass<'_>,
        bind_group: &wgpu::BindGroup,
        size: (u32, u32),
    ) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, bind_group, &[]);
        pass.dispatch_workgroups(size.0.div_ceil(WORKGROUP), size.1.div_ceil(WORKGROUP), 1);
    }
}

/// Number of mip levels down to 1×1.
pub(crate) fn pyramid_levels((w, h): (u32, u32)) -> u32 {
    32 - w.max(h).max(1).leading_zeros()
}

pub(crate) fn level_size((w, h): (u32, u32), level: u32) -> (u32, u32) {
    ((w >> level).max(1), (h >> level).max(1))
}

/// The smallest pyramid level still at least as large as `display` in both dimensions, so the
/// display pass always downsamples by less than 2× (or upsamples from level 0).
pub(crate) fn source_level(full: (u32, u32), display: (u32, u32)) -> u32 {
    let mut level = 0;
    loop {
        let next = level_size(full, level + 1);
        if next.0 < display.0 || next.1 < display.1 || next == level_size(full, level) {
            return level;
        }
        level += 1;
    }
}

pub(crate) fn extent(width: u32, height: u32) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

pub(crate) fn working_texture(
    device: &wgpu::Device,
    label: &str,
    size: (u32, u32),
    mips: u32,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: extent(size.0, size.1),
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: WORKING_FORMAT,
        usage: wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// Bytes a working texture of `size` with `mips` levels occupies (approximately).
pub(crate) fn working_bytes(size: (u32, u32), mips: u32) -> u64 {
    (0..mips)
        .map(|l| {
            let (w, h) = level_size(size, l);
            w as u64 * h as u64 * 8
        })
        .sum()
}

pub(crate) fn view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&Default::default())
}

pub(crate) fn level_view(texture: &wgpu::Texture, level: u32) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        base_mip_level: level,
        mip_level_count: Some(1),
        ..Default::default()
    })
}

pub(crate) fn tex_entry(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    }
}

pub(crate) fn sampler_entry(binding: u32, sampler: &wgpu::Sampler) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::Sampler(sampler),
    }
}

/// Converts IEEE half-precision bits to f32 (for reading `Rgba16Float` back in tests/tools).
pub(crate) fn f16_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((bits >> 10) & 0x1f) as i32;
    let mant = (bits & 0x3ff) as f32;
    match exp {
        0 => sign * mant * 2f32.powi(-24),
        31 if mant == 0.0 => sign * f32::INFINITY,
        31 => f32::NAN,
        _ => sign * (1.0 + mant / 1024.0) * 2f32.powi(exp - 15),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pyramid_level_choice() {
        assert_eq!(pyramid_levels((4346, 5522)), 13);
        assert_eq!(pyramid_levels((1, 1)), 1);
        // 24 MP shown at 645×820: levels are 2173×2761, 1086×1380, 543×690 -> use level 2.
        assert_eq!(source_level((4346, 5522), (645, 820)), 2);
        // Display at or above full size reads level 0.
        assert_eq!(source_level((1612, 2048), (1612, 2048)), 0);
        assert_eq!(source_level((100, 100), (300, 300)), 0);
        // Exactly half size can use level 1 (an exact 2x2 box).
        assert_eq!(source_level((800, 600), (400, 300)), 1);
    }

    #[test]
    fn half_floats() {
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0xc000), -2.0);
        assert_eq!(f16_to_f32(0x3555), 0.333_251_95);
        assert_eq!(f16_to_f32(0x0001), 2f32.powi(-24));
        assert_eq!(f16_to_f32(0x7bff), 65504.0);
    }
}
