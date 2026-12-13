//! wgpu 设备 / 交换链管理（Windows 优先 DX12，失败回退 Vulkan / GL）。

pub mod image;

use egui_wgpu::wgpu;
use egui_winit::winit::window::Window;
use std::sync::Arc;

pub struct Gpu {
    pub surface: wgpu::Surface<'static>,
    #[allow(dead_code)]
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub config: wgpu::SurfaceConfiguration,
}

impl Gpu {
    pub fn new(window: Arc<Window>) -> Result<Self, String> {
        let size = window.inner_size();
        let attempts: &[wgpu::Backends] = if cfg!(windows) {
            &[wgpu::Backends::DX12, wgpu::Backends::all()]
        } else {
            &[wgpu::Backends::PRIMARY, wgpu::Backends::all()]
        };
        let mut last_err = String::new();
        for &backends in attempts {
            let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
            desc.backends = backends;
            let desc = desc.with_env();
            let instance = wgpu::Instance::new(desc);
            let surface = match instance.create_surface(window.clone()) {
                Ok(s) => s,
                Err(e) => {
                    last_err = e.to_string();
                    continue;
                }
            };
            let adapter = match pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            })) {
                Ok(a) => a,
                Err(e) => {
                    log::warn!("request_adapter ({backends:?}) 失败: {e}");
                    last_err = e.to_string();
                    continue;
                }
            };
            let info = adapter.get_info();
            log::info!("GPU: {} ({:?})", info.name, info.backend);
            // 申请适配器支持的最大纹理尺寸（通常 16384）
            let limits = wgpu::Limits::default().using_resolution(adapter.limits());
            let (device, queue) = match pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("swiftview"),
                required_features: wgpu::Features::empty(),
                required_limits: limits,
                memory_hints: wgpu::MemoryHints::Performance,
                ..Default::default()
            })) {
                Ok(d) => d,
                Err(e) => {
                    log::warn!("request_device ({:?}) 失败: {e}", info.backend);
                    last_err = e.to_string();
                    continue;
                }
            };

            let caps = surface.get_capabilities(&adapter);
            // egui 期望 gamma 空间的帧缓冲，选非 sRGB 格式
            let format = caps
                .formats
                .iter()
                .copied()
                .find(|f| matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm))
                .unwrap_or(caps.formats[0]);
            let Some(mut config) = surface.get_default_config(&adapter, size.width.max(1), size.height.max(1)) else {
                last_err = crate::i18n::tr("surface 不被该 GPU 支持").into();
                continue;
            };
            config.format = format;
            config.view_formats = vec![];
            config.present_mode = wgpu::PresentMode::AutoVsync;
            config.desired_maximum_frame_latency = 2;
            surface.configure(&device, &config);
            return Ok(Self { surface, adapter, device, queue, config });
        }
        Err(crate::tf!("无法初始化 GPU: {0}", last_err))
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if w == 0 || h == 0 {
            return;
        }
        self.config.width = w;
        self.config.height = h;
        self.surface.configure(&self.device, &self.config);
    }

    pub fn max_texture_side(&self) -> u32 {
        self.device.limits().max_texture_dimension_2d
    }
}
