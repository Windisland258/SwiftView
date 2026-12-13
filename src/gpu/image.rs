//! 大图 GPU 渲染：
//! - 小图（≤4096）：单张纹理 + 完整 Mipmap 链（GPU 生成），缩小时三线性过滤无锯齿。
//! - 大图（>4096，含 >16384 超出显卡纹理上限的图）：
//!   底层 = ≤4096 的高质量预览层（CPU 面积平均 + GPU Mipmap），覆盖缩小/适应窗口场景；
//!   放大到超过预览层精度时，按需上传可见区域的 2048² 原图分块（各带 Mipmap），
//!   分块显存按 LRU 上限回收，因此 100MB+ / 30000px 级别图片既不崩也不糊。

use crate::decode::{DecodedImage, Rgba};
use bytemuck::{Pod, Zeroable};
use egui_wgpu::wgpu;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

pub const TILE: u32 = 2048;
/// 常驻显存的原图分块上限（2048² RGBA8 + mips ≈ 21 MB/块）
const MAX_RESIDENT_TILES: usize = 40;
/// 每帧最多上传的分块数，避免单帧卡顿；未到位的区域先由预览层顶替。
const MAX_UPLOADS_PER_FRAME: usize = 2;
const TEX_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    viewport: [f32; 2],
    _pad: [f32; 2],
    checker_a: [f32; 4],
    checker_b: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Inst {
    dst: [f32; 4],
    uv: [f32; 4],
    /// x = 不透明度（切图淡入淡出用）
    p: [f32; 4],
}

/// 切图淡入淡出时长
const FADE: std::time::Duration = std::time::Duration::from_millis(140);

struct Fading {
    img: GpuImage,
    origin: [f32; 2],
    scale: f32,
}

struct GpuTex {
    tex: wgpu::Texture,
    bind: wgpu::BindGroup,
}

pub struct GpuImage {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    src: Arc<DecodedImage>,
    base: GpuTex,
    /// 预览层相对原图的比例（小图 = 1.0）
    base_scale: f32,
    tiled: bool,
    tiles: HashMap<(u32, u32), (GpuTex, u64)>,
    /// 查看时的旋转（顺时针 90° 的次数，0~3）；只影响显示，不改文件
    pub rot: u8,
}

impl GpuImage {
    /// 旋转后的显示尺寸
    pub fn dims(&self) -> (u32, u32) {
        if self.rot % 2 == 1 { (self.height, self.width) } else { (self.width, self.height) }
    }

    /// 显示的还是超大图的临时低清预览
    pub fn is_provisional(&self) -> bool {
        self.src.provisional
    }
}

/// 每帧的视图参数（物理像素）。
pub struct ViewParams {
    pub viewport: [f32; 2],
    pub origin: [f32; 2],
    pub scale: f32,
    #[allow(dead_code)]
    pub bg: [f32; 3],
    pub checker: [[f32; 3]; 2],
    /// 放大时用双三次插值（小图 / 小视频放大到适应窗口）
    pub smooth: bool,
}

pub struct ImageRenderer {
    pipeline: wgpu::RenderPipeline,
    globals_layout: wgpu::BindGroupLayout,
    samplers: (wgpu::Sampler, wgpu::Sampler),
    globals_buf: wgpu::Buffer,
    globals_linear: wgpu::BindGroup,
    globals_nearest: wgpu::BindGroup,
    tex_layout: wgpu::BindGroupLayout,
    mip_pipeline: wgpu::RenderPipeline,
    mip_layout: wgpu::BindGroupLayout,
    mip_sampler: wgpu::Sampler,
    inst_buf: wgpu::Buffer,
    inst_cap: usize,
    draws: Vec<(wgpu::BindGroup, u32)>,
    use_nearest: bool,
    frame: u64,
    pub image: Option<GpuImage>,
    prev: Option<Fading>,
    fade_start: Option<std::time::Instant>,
}

impl ImageRenderer {
    pub fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("shaders/image.wgsl"));
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("image-tex"),
            entries: &[tex_entry(0)],
        });
        let globals_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mk_sampler = |mag: wgpu::FilterMode| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("image"),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                mag_filter: mag,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            })
        };
        let mk_globals = |s: &wgpu::Sampler| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("globals"),
                layout: &globals_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: globals_buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(s) },
                ],
            })
        };
        let samplers = (mk_sampler(wgpu::FilterMode::Linear), mk_sampler(wgpu::FilterMode::Nearest));
        let globals_linear = mk_globals(&samplers.0);
        let globals_nearest = mk_globals(&samplers.1);

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("image"),
            bind_group_layouts: &[Some(&globals_layout), Some(&tex_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("image"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Inst>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        // Mipmap 生成管线
        let mip_shader = device.create_shader_module(wgpu::include_wgsl!("shaders/mipgen.wgsl"));
        let mip_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mipgen"),
            entries: &[
                tex_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let mip_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mipgen"),
            bind_group_layouts: &[Some(&mip_layout)],
            immediate_size: 0,
        });
        let mip_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mipgen"),
            layout: Some(&mip_pl),
            vertex: wgpu::VertexState {
                module: &mip_shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &mip_shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(TEX_FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let mip_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("mipgen"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let inst_cap = 64;
        let inst_buf = make_inst_buf(device, inst_cap);
        Self {
            pipeline,
            globals_layout,
            samplers,
            globals_buf,
            globals_linear,
            globals_nearest,
            tex_layout,
            mip_pipeline,
            mip_layout,
            mip_sampler,
            inst_buf,
            inst_cap,
            draws: Vec::new(),
            use_nearest: false,
            frame: 0,
            image: None,
            prev: None,
            fade_start: None,
        }
    }

    /// 再开一个渲染器（对比模式每格一个），复用已编译好的管线：
    /// DX12 上每编译一次着色器管线要几十到上百毫秒，进对比时不能每格都编一遍
    pub fn share(&self, device: &wgpu::Device) -> Self {
        let globals_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mk_globals = |s: &wgpu::Sampler| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("globals"),
                layout: &self.globals_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: globals_buf.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(s) },
                ],
            })
        };
        let inst_cap = 64;
        Self {
            pipeline: self.pipeline.clone(),
            globals_layout: self.globals_layout.clone(),
            samplers: self.samplers.clone(),
            globals_linear: mk_globals(&self.samplers.0),
            globals_nearest: mk_globals(&self.samplers.1),
            globals_buf,
            tex_layout: self.tex_layout.clone(),
            mip_pipeline: self.mip_pipeline.clone(),
            mip_layout: self.mip_layout.clone(),
            mip_sampler: self.mip_sampler.clone(),
            inst_buf: make_inst_buf(device, inst_cap),
            inst_cap,
            draws: Vec::new(),
            use_nearest: false,
            frame: 0,
            image: None,
            prev: None,
            fade_start: None,
        }
    }

    /// 当前图被重命名：只改记录的路径，纹理不动
    pub fn rename_current(&mut self, from: &std::path::Path, to: PathBuf) {
        if let Some(i) = self.image.as_mut()
            && i.path == from
        {
            i.path = to;
        }
    }

    pub fn current_path(&self) -> Option<&PathBuf> {
        self.image.as_ref().map(|i| &i.path)
    }

    /// 切换显示的图片：上传基础层（小图=原图，大图=预览层）并生成 Mipmap。
    /// `fade_from`：旧图当时的 (origin, scale)，给出时旧图淡出、新图淡入。
    pub fn set_image(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        path: PathBuf,
        img: Arc<DecodedImage>,
        fade_from: Option<([f32; 2], f32)>,
    ) {
        let keep_rot = self.image.as_ref().filter(|i| i.path == path).map_or(0, |i| i.rot);
        match (self.image.take(), fade_from) {
            (Some(mut old), Some((origin, scale))) => {
                old.tiles.clear(); // 淡出只需要基础层，分块显存立即释放
                self.prev = Some(Fading { img: old, origin, scale });
                self.fade_start = Some(std::time::Instant::now());
            }
            _ => {
                self.prev = None;
                self.fade_start = None;
            }
        }
        let (base_src, tiled): (&Rgba, bool) = match &img.preview {
            Some(p) if img.provisional => (p, false),
            Some(p) if img.needs_tiling() => (p, true),
            _ => (&img.full, false),
        };
        let base = self.upload(device, queue, base_src, 0, 0, base_src.width, base_src.height);
        let base_scale = base_src.width as f32 / img.full.width as f32;
        self.image = Some(GpuImage {
            path,
            width: img.width(),
            height: img.height(),
            base,
            base_scale,
            tiled,
            tiles: HashMap::new(),
            src: img,
            rot: keep_rot,
        });
    }

    /// 动图换帧：覆盖基础纹理第 0 级并重建 Mipmap（动图不走分块）。
    pub fn set_frame(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, frame: &Rgba) {
        let Some(img) = self.image.as_ref() else { return };
        if img.tiled || frame.width != img.width || frame.height != img.height {
            return;
        }
        let tex = &img.base.tex;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &frame.pixels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(frame.width * 4), rows_per_image: Some(frame.height) },
            wgpu::Extent3d { width: frame.width, height: frame.height, depth_or_array_layers: 1 },
        );
        self.gen_mips(device, queue, tex, tex.mip_level_count());
    }

    pub fn clear(&mut self) {
        self.image = None;
        self.prev = None;
        self.fade_start = None;
    }

    /// 上传 `src` 中 (x,y,w,h) 子区域为一张带完整 Mipmap 的纹理。
    #[allow(clippy::too_many_arguments)]
    fn upload(&self, device: &wgpu::Device, queue: &wgpu::Queue, src: &Rgba, x: u32, y: u32, w: u32, h: u32) -> GpuTex {
        let mips = 32 - w.max(h).leading_zeros();
        let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("image"),
            size,
            mip_level_count: mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TEX_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let offset = (y as u64 * src.width as u64 + x as u64) * 4;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &src.pixels,
            wgpu::TexelCopyBufferLayout {
                offset,
                bytes_per_row: Some(src.width * 4),
                rows_per_image: Some(h),
            },
            size,
        );
        self.gen_mips(device, queue, &tex, mips);
        let view = tex.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("image-tex"),
            layout: &self.tex_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) }],
        });
        GpuTex { tex, bind }
    }

    fn gen_mips(&self, device: &wgpu::Device, queue: &wgpu::Queue, tex: &wgpu::Texture, mips: u32) {
        if mips <= 1 {
            return;
        }
        let mut enc = device.create_command_encoder(&Default::default());
        let views: Vec<_> = (0..mips)
            .map(|l| {
                tex.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: l,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        for l in 1..mips as usize {
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mipgen"),
                layout: &self.mip_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&views[l - 1]) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.mip_sampler) },
                ],
            });
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mipgen"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &views[l],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.mip_pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([enc.finish()]);
    }

    /// 计算本帧需要绘制的四边形，按需上传可见分块。返回 true 表示还有分块没传完，需要继续重绘。
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, v: &ViewParams) -> bool {
        self.frame += 1;
        self.draws.clear();
        queue.write_buffer(
            &self.globals_buf,
            0,
            bytemuck::bytes_of(&Globals {
                viewport: v.viewport,
                _pad: [0.0; 2],
                checker_a: [v.checker[0][0], v.checker[0][1], v.checker[0][2], 1.0],
                checker_b: [v.checker[1][0], v.checker[1][1], v.checker[1][2], 1.0],
            }),
        );
        let Some(img) = self.image.take() else { return false };
        let mut img = img;
        let s = v.scale;
        // 1:1 及以上对齐到整像素，保证像素级锐利
        let ox = v.origin[0].round();
        let oy = v.origin[1].round();
        // 高质量放大需要线性采样器；否则 ≥200% 用最近邻看像素
        let smooth = v.smooth && s > 1.0 && !img.tiled;
        let sm = if smooth { 1.0 } else { 0.0 };
        self.use_nearest = s >= 2.0 && !smooth;

        let mut insts: Vec<Inst> = Vec::with_capacity(16);
        let mut pending = false;
        // 淡入淡出：t 从 0 到 1；旧图线性淡出，新图 ease-out 淡入
        let t = self.fade_start.map_or(1.0, |st| (st.elapsed().as_secs_f32() / FADE.as_secs_f32()).min(1.0));
        if t >= 1.0 {
            self.prev = None;
            self.fade_start = None;
        }
        let a_new = 1.0 - (1.0 - t).powi(3);
        if let Some(f) = &self.prev {
            pending = true;
            self.draws.push((f.img.base.bind.clone(), insts.len() as u32));
            let (fw, fh) = f.img.dims();
            insts.push(Inst {
                dst: [f.origin[0].round(), f.origin[1].round(), fw as f32 * f.scale, fh as f32 * f.scale],
                uv: [0.0, 0.0, 1.0, 1.0],
                p: [1.0 - t, if v.smooth && f.scale > 1.0 && !f.img.tiled { 1.0 } else { 0.0 }, f.img.rot as f32, 0.0],
            });
        }
        let rot = img.rot % 4;
        let (rw, rh) = img.dims();
        self.draws.push((img.base.bind.clone(), insts.len() as u32));
        insts.push(Inst {
            dst: [ox, oy, rw as f32 * s, rh as f32 * s],
            uv: [0.0, 0.0, 1.0, 1.0],
            p: [a_new, sm, rot as f32, 0.0],
        });

        if img.tiled && s > img.base_scale * 1.001 {
            // 视口在“旋转后”坐标里的可见范围，再换回原图坐标挑分块
            let vx0 = ((0.0 - ox) / s).max(0.0);
            let vy0 = ((0.0 - oy) / s).max(0.0);
            let vx1 = ((v.viewport[0] - ox) / s).min(rw as f32);
            let vy1 = ((v.viewport[1] - oy) / s).min(rh as f32);
            let (w, h) = (img.width as f32, img.height as f32);
            let (ix0, iy0, ix1, iy1) = match rot {
                1 => (vy0, h - vy1, vy1, h - vy0),
                2 => (w - vx1, h - vy1, w - vx0, h - vy0),
                3 => (w - vy1, vx0, w - vy0, vx1),
                _ => (vx0, vy0, vx1, vy1),
            };
            let (ix0, iy0) = (ix0.max(0.0), iy0.max(0.0));
            if ix1 > ix0 && iy1 > iy0 {
                let (c0, c1) = ((ix0 as u32) / TILE, (ix1.ceil() as u32).div_ceil(TILE));
                let (r0, r1) = ((iy0 as u32) / TILE, (iy1.ceil() as u32).div_ceil(TILE));
                let mut uploads = 0;
                // 从视口中心向外上传，最先看到的先清晰
                let mut want: Vec<(u32, u32)> = (r0..r1).flat_map(|r| (c0..c1).map(move |c| (c, r))).collect();
                let (cx, cy) = ((c0 + c1) as f32 / 2.0, (r0 + r1) as f32 / 2.0);
                want.sort_by(|a, b| {
                    let da = (a.0 as f32 + 0.5 - cx).powi(2) + (a.1 as f32 + 0.5 - cy).powi(2);
                    let db = (b.0 as f32 + 0.5 - cx).powi(2) + (b.1 as f32 + 0.5 - cy).powi(2);
                    da.total_cmp(&db)
                });
                for (c, r) in want {
                    let x = c * TILE;
                    let y = r * TILE;
                    let tw = TILE.min(img.width - x);
                    let th = TILE.min(img.height - y);
                    if !img.tiles.contains_key(&(c, r)) {
                        if uploads >= MAX_UPLOADS_PER_FRAME {
                            pending = true;
                            continue;
                        }
                        uploads += 1;
                        let t = self.upload(device, queue, &img.src.full, x, y, tw, th);
                        img.tiles.insert((c, r), (t, self.frame));
                    }
                    let entry = img.tiles.get_mut(&(c, r)).unwrap();
                    entry.1 = self.frame;
                    self.draws.push((entry.0.bind.clone(), insts.len() as u32));
                    let (x, y, tw, th) = (x as f32, y as f32, tw as f32, th as f32);
                    let (rx, ry, rtw, rth) = match rot {
                        1 => (h - (y + th), x, th, tw),
                        2 => (w - (x + tw), h - (y + th), tw, th),
                        3 => (y, w - (x + tw), th, tw),
                        _ => (x, y, tw, th),
                    };
                    insts.push(Inst {
                        dst: [ox + rx * s, oy + ry * s, rtw * s, rth * s],
                        uv: [0.0, 0.0, 1.0, 1.0],
                        p: [a_new, 0.0, rot as f32, 0.0],
                    });
                }
            }
            // LRU 回收不可见分块
            while img.tiles.len() > MAX_RESIDENT_TILES {
                let victim = img
                    .tiles
                    .iter()
                    .filter(|(_, (_, f))| *f != self.frame)
                    .min_by_key(|(_, (_, f))| *f)
                    .map(|(k, _)| *k);
                match victim {
                    Some(k) => {
                        img.tiles.remove(&k);
                    }
                    None => break,
                }
            }
        }
        self.image = Some(img);

        if insts.len() > self.inst_cap {
            self.inst_cap = insts.len().next_power_of_two();
            self.inst_buf = make_inst_buf(device, self.inst_cap);
        }
        queue.write_buffer(&self.inst_buf, 0, bytemuck::cast_slice(&insts));
        pending
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.draws.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, if self.use_nearest { &self.globals_nearest } else { &self.globals_linear }, &[]);
        pass.set_vertex_buffer(0, self.inst_buf.slice(..));
        for (bind, i) in &self.draws {
            pass.set_bind_group(1, bind, &[]);
            pass.draw(0..4, *i..*i + 1);
        }
    }

    /// 当前图旋转 90°（`cw` = 顺时针）。返回新的旋转后尺寸。
    pub fn rotate(&mut self, cw: bool) -> Option<(u32, u32)> {
        let i = self.image.as_mut()?;
        i.rot = if cw { (i.rot + 1) % 4 } else { (i.rot + 3) % 4 };
        Some(i.dims())
    }

    pub fn resident_tiles(&self) -> usize {
        self.image.as_ref().map_or(0, |i| i.tiles.len())
    }
}

fn tex_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn make_inst_buf(device: &wgpu::Device, cap: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("instances"),
        size: (cap * std::mem::size_of::<Inst>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}
