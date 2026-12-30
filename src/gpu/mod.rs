//! wgpu 设备 / 交换链管理（Windows 优先 DX12，失败回退 Vulkan / GL）。

pub mod image;

use crossbeam_channel::{Receiver, bounded};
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

/// 进程一启动就在后台准备好的 GPU 设备和渲染管线（不依赖窗口），和建窗口、读图同时进行。
pub struct Early {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    format: wgpu::TextureFormat,
    images: image::ImageRenderer,
    egui: egui_wgpu::Renderer,
}

/// 事先猜的帧缓冲格式：DX12 / Vulkan 桌面窗口基本都支持
const LIKELY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

pub fn spawn_early() -> Receiver<Early> {
    let (tx, rx) = bounded(1);
    std::thread::Builder::new()
        .name("gpu-init".into())
        .spawn(move || {
            let t = std::time::Instant::now();
            let instance = new_instance(if cfg!(windows) { wgpu::Backends::DX12 } else { wgpu::Backends::PRIMARY });
            let Ok(adapter) = pollster::block_on(instance.request_adapter(&adapter_options(None))) else { return };
            let Ok((device, queue)) = open_device(&adapter) else { return };
            let t_dev = t.elapsed();
            let (images, egui) = renderers(&device, LIKELY_FORMAT);
            log::info!("后台准备 GPU：设备 {} ms · 渲染器 {} ms", t_dev.as_millis(), (t.elapsed() - t_dev).as_millis());
            let _ = tx.send(Early { instance, adapter, device, queue, format: LIKELY_FORMAT, images, egui });
        })
        .ok();
    rx
}

fn new_instance(backends: wgpu::Backends) -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backends;
    wgpu::Instance::new(desc.with_env())
}

fn adapter_options<'a, 'b>(surface: Option<&'a wgpu::Surface<'b>>) -> wgpu::RequestAdapterOptions<'a, 'b> {
    wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: surface,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }
}

fn open_device(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue), wgpu::RequestDeviceError> {
    let info = adapter.get_info();
    log::info!("GPU: {} ({:?})", info.name, info.backend);
    // 申请适配器支持的最大纹理尺寸（通常 16384）
    let limits = wgpu::Limits::default().using_resolution(adapter.limits());
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("swiftview"),
        required_features: wgpu::Features::empty(),
        required_limits: limits,
        memory_hints: wgpu::MemoryHints::Performance,
        ..Default::default()
    }))
}

fn renderers(device: &wgpu::Device, format: wgpu::TextureFormat) -> (image::ImageRenderer, egui_wgpu::Renderer) {
    (image::ImageRenderer::new(device, format), egui_wgpu::Renderer::new(device, format, Default::default()))
}

fn surface_config(surface: &wgpu::Surface, adapter: &wgpu::Adapter, w: u32, h: u32) -> Option<wgpu::SurfaceConfiguration> {
    let caps = surface.get_capabilities(adapter);
    let mut config = surface.get_default_config(adapter, w.max(1), h.max(1))?;
    // egui 期望 gamma 空间的帧缓冲，选非 sRGB 格式
    config.format = [LIKELY_FORMAT, wgpu::TextureFormat::Rgba8Unorm].into_iter().find(|f| caps.formats.contains(f)).or(caps.formats.first().copied())?;
    config.view_formats = vec![];
    config.present_mode = wgpu::PresentMode::AutoVsync;
    config.desired_maximum_frame_latency = 2;
    Some(config)
}

impl Gpu {
    /// 用后台准备好的设备接上窗口；后台失败或不兼容时从头走一遍（含 Vulkan / GL 回退）
    pub fn new(window: Arc<Window>, early: Receiver<Early>) -> Result<(Self, image::ImageRenderer, egui_wgpu::Renderer), String> {
        if let Ok(e) = early.recv() {
            match e.instance.create_surface(window.clone()) {
                Ok(surface) if e.adapter.is_surface_supported(&surface) => {
                    let size = window.inner_size();
                    if let Some(config) = surface_config(&surface, &e.adapter, size.width, size.height) {
                        surface.configure(&e.device, &config);
                        let (images, egui) = if config.format == e.format { (e.images, e.egui) } else { renderers(&e.device, config.format) };
                        return Ok((Self { surface, adapter: e.adapter, device: e.device, queue: e.queue, config }, images, egui));
                    }
                }
                Ok(_) => log::warn!("后台准备的显卡不支持这个窗口，重新选择"),
                Err(err) => log::warn!("create_surface: {err}"),
            }
        }
        let gpu = Self::new_full(window)?;
        let (images, egui) = renderers(&gpu.device, gpu.config.format);
        Ok((gpu, images, egui))
    }

    fn new_full(window: Arc<Window>) -> Result<Self, String> {
        let size = window.inner_size();
        let attempts: &[wgpu::Backends] = if cfg!(windows) {
            &[wgpu::Backends::DX12, wgpu::Backends::all()]
        } else {
            &[wgpu::Backends::PRIMARY, wgpu::Backends::all()]
        };
        let mut last_err = String::new();
        for &backends in attempts {
            let instance = new_instance(backends);
            let surface = match instance.create_surface(window.clone()) {
                Ok(s) => s,
                Err(e) => {
                    last_err = e.to_string();
                    continue;
                }
            };
            let adapter = match pollster::block_on(instance.request_adapter(&adapter_options(Some(&surface)))) {
                Ok(a) => a,
                Err(e) => {
                    log::warn!("request_adapter ({backends:?}) 失败: {e}");
                    last_err = e.to_string();
                    continue;
                }
            };
            let (device, queue) = match open_device(&adapter) {
                Ok(d) => d,
                Err(e) => {
                    log::warn!("request_device ({backends:?}) 失败: {e}");
                    last_err = e.to_string();
                    continue;
                }
            };

            let Some(config) = surface_config(&surface, &adapter, size.width, size.height) else {
                last_err = crate::i18n::tr("surface 不被该 GPU 支持").into();
                continue;
            };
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
