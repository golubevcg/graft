use std::fmt;
use std::sync::RwLock;

/// Engine submissions and the window surface's reconfiguration must not overlap: wgpu fails
/// `Surface::configure` (an error the UI can only treat as fatal) when another thread submits
/// while it waits for the GPU to go idle. The engine's submissions ([`submit`]) hold this for
/// reading; the UI thread holds it for writing while the window may reconfigure its surface (a
/// resize). Never take it for writing on a thread that submits through [`submit`].
pub static SUBMIT_GATE: RwLock<()> = RwLock::new(());

/// Submits `commands` on `queue`, through [`SUBMIT_GATE`].
pub fn submit(queue: &wgpu::Queue, commands: wgpu::CommandBuffer) -> wgpu::SubmissionIndex {
    let _open = SUBMIT_GATE.read().unwrap_or_else(|e| e.into_inner());
    queue.submit([commands])
}

/// How to pick the GPU.
#[derive(Clone, Debug)]
pub struct GpuOptions {
    pub backends: wgpu::Backends,
    pub power_preference: wgpu::PowerPreference,
}

impl Default for GpuOptions {
    /// Honours `WGPU_BACKEND`, `WGPU_POWER_PREF` and `WGPU_ADAPTER_NAME`.
    fn default() -> Self {
        Self {
            backends: wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY),
            power_preference: wgpu::PowerPreference::from_env()
                .unwrap_or(wgpu::PowerPreference::HighPerformance),
        }
    }
}

/// The wgpu instance, adapter, device and queue shared by the engine and the UI.
///
/// The render engine owns device creation (so it gets the limits compute kernels need) and the
/// UI is handed the same objects. One device means textures can be shared with no copies.
#[derive(Clone, Debug)]
pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Gpu {
    pub fn new(options: &GpuOptions) -> Result<Self, GpuError> {
        pollster::block_on(Self::new_async(options))
    }

    pub async fn new_async(options: &GpuOptions) -> Result<Self, GpuError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: options.backends,
            flags: wgpu::InstanceFlags::from_build_config().with_env(),
            memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
            // Default DX12 presentation is a flip-model HWND swapchain. The window is opaque, so
            // the composition swapchain Slint would pick for transparency is not needed.
            backend_options: wgpu::BackendOptions::from_env_or_default(),
            display: None,
        });

        let adapter = match wgpu::util::initialize_adapter_from_env(&instance, None).await {
            Ok(adapter) => adapter,
            Err(_) => instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: options.power_preference,
                    force_fallback_adapter: false,
                    // On desktop DX12 / Vulkan / Metal every hardware adapter can present.
                    compatible_surface: None,
                    apply_limit_buckets: false,
                })
                .await
                .map_err(GpuError::NoAdapter)?,
        };

        // Default WebGPU limits (compute + storage textures), plus the adapter's own maximum
        // texture size so 24-60 MP images fit in a single texture.
        let mut required_limits = wgpu::Limits::default().using_resolution(adapter.limits());
        // Drawn masks are rasterised into a buffer of one u32 per pixel (see renderer.rs):
        // allow as large a buffer as the adapter has (a 60 MP photo needs 240 MB).
        let adapter_limits = adapter.limits();
        required_limits.max_storage_buffer_binding_size = adapter_limits
            .max_storage_buffer_binding_size
            .max(required_limits.max_storage_buffer_binding_size);
        required_limits.max_buffer_size = adapter_limits
            .max_buffer_size
            .max(required_limits.max_buffer_size);
        // Enable everything non-experimental the adapter has (as Slint does for its own device),
        // which includes TIMESTAMP_QUERY for kernel profiling where available.
        let required_features = adapter.features() - wgpu::Features::all_experimental_mask();

        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("graft"),
                required_features,
                required_limits,
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
                memory_hints: wgpu::MemoryHints::Performance,
                trace: wgpu::Trace::default(),
            })
            .await
            .map_err(GpuError::Device)?;

        Ok(Self {
            instance,
            adapter,
            device,
            queue,
        })
    }

    /// One line describing the adapter, for logs.
    pub fn describe(&self) -> String {
        let info = self.adapter.get_info();
        format!(
            "{} ({:?}, {:?}, driver {} {})",
            info.name, info.backend, info.device_type, info.driver, info.driver_info
        )
    }

    /// Whether it is a renderer in software, not a graphics card (Windows' own, on a PC or
    /// virtual machine without one).
    pub fn is_software(&self) -> bool {
        self.adapter.get_info().device_type == wgpu::DeviceType::Cpu
    }

    pub fn supports_timestamps(&self) -> bool {
        self.device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
    }
}

#[derive(Debug)]
pub enum GpuError {
    NoAdapter(wgpu::RequestAdapterError),
    Device(wgpu::RequestDeviceError),
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GpuError::NoAdapter(e) => write!(f, "no suitable GPU adapter: {e}"),
            GpuError::Device(e) => write!(f, "could not create GPU device: {e}"),
        }
    }
}

impl std::error::Error for GpuError {}
