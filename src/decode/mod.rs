//! 解码管线：按文件头魔数分派到最快的解码器，统一输出 RGBA8。
//!
//! - JPEG：zune-jpeg（SIMD），解析 EXIF Orientation 并转正
//! - PNG ：png crate（fdeflate 后端），16bit/调色板/灰度统一规整到 RGBA8
//! - 其他：image crate 兜底（WebP/GIF/BMP/TIFF/ICO），Phase 2 增加 WIC 兜底（HEIC/AVIF）
//!
//! 超过 [`TILE_THRESHOLD`] 的大图额外生成 ≤ [`PREVIEW_MAX`] 的高质量缩小预览层，
//! 供 GPU 在缩小显示时使用，避免把整张巨图塞进显存。

mod animated;
pub mod embedded;
pub mod jpeg;
pub mod orient;
mod png_dec;
pub mod resample;
#[cfg(windows)]
pub mod shellthumb;
#[cfg(windows)]
pub mod wic;

use std::path::Path;
use std::time::Instant;

/// 任一边超过此值即走 GPU 分块渲染。
pub const TILE_THRESHOLD: u32 = 4096;
/// 预览层最长边。
pub const PREVIEW_MAX: u32 = 4096;

#[derive(Clone)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Rgba {
    pub fn bytes(&self) -> usize {
        self.pixels.len()
    }
}

pub struct DecodedImage {
    /// 原始分辨率像素（已按 EXIF 转正，已做色彩管理）
    pub full: Rgba,
    /// 图片内嵌 ICC（无则为 None，按 sRGB 处理）
    pub icc: Option<Vec<u8>>,
    /// 是否已执行 ICC 转换
    pub color_managed: bool,
    /// 动图帧（含第 0 帧，与 full 相同）及每帧时长 ms
    pub anim: Option<Vec<(Rgba, u32)>>,
    /// 临时低清预览：full.pixels 为空，只有 preview 可用
    pub provisional: bool,
    /// 仅大图才有的缩小预览层
    pub preview: Option<Rgba>,
    pub format: &'static str,
    pub file_size: u64,
    pub decode_ms: f32,
}

impl DecodedImage {
    pub fn width(&self) -> u32 {
        self.full.width
    }
    pub fn height(&self) -> u32 {
        self.full.height
    }
    pub fn mem_bytes(&self) -> usize {
        self.full.bytes()
            + self.preview.as_ref().map_or(0, Rgba::bytes)
            + self.anim.as_ref().map_or(0, |a| a.iter().map(|(f, _)| f.bytes()).sum())
    }
    pub fn needs_tiling(&self) -> bool {
        !self.provisional && (self.full.width > TILE_THRESHOLD || self.full.height > TILE_THRESHOLD)
    }
}

pub fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    let data = std::fs::read(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => crate::i18n::tr("文件不存在或已被移走").to_string(),
        std::io::ErrorKind::PermissionDenied => crate::i18n::tr("没有读取权限").to_string(),
        _ => crate::tf!("读取失败：{0}", e),
    })?;
    if data.is_empty() {
        return Err(crate::i18n::tr("文件是空的（0 字节）").into());
    }
    Ok(data)
}

#[allow(dead_code)]
pub fn decode_file(path: &Path, color: &crate::color::ColorCtx) -> Result<DecodedImage, String> {
    let data = read_file(path)?;
    decode_data(path, data, color)
}

/// 超大 JPEG（≥ 24MP）先出低清预览；返回 None 表示不需要或做不到
pub fn quick_preview(data: &[u8], color: &crate::color::ColorCtx) -> Option<DecodedImage> {
    if !data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return None;
    }
    let (w, h, orientation) = jpeg::probe(data)?;
    if (w as u64) * (h as u64) < 24_000_000 {
        return None;
    }
    #[cfg(windows)]
    {
        let t = Instant::now();
        let small = wic::decode_scaled(data, 2048).ok()?;
        let small = orient::apply(small, orientation);
        let (fw, fh) = if orientation >= 5 { (h, w) } else { (w, h) };
        let mut img = DecodedImage {
            full: Rgba { width: fw, height: fh, pixels: Vec::new() },
            icc: None,
            color_managed: false,
            anim: None,
            preview: Some(small),
            format: "JPEG",
            file_size: data.len() as u64,
            decode_ms: 0.0,
            provisional: true,
        };
        color.apply(&mut img);
        img.decode_ms = t.elapsed().as_secs_f32() * 1000.0;
        log::info!("quick preview {fw}x{fh} in {:.1} ms", img.decode_ms);
        Some(img)
    }
    #[cfg(not(windows))]
    {
        let _ = (color, orientation);
        None
    }
}

pub fn decode_data(path: &Path, data: Vec<u8>, color: &crate::color::ColorCtx) -> Result<DecodedImage, String> {
    let t0 = Instant::now();
    let file_size = data.len() as u64;
    let t_read = t0.elapsed();
    let Decoded { rgba: full, format, icc, anim } = decode_bytes(&data).map_err(|e| {
        log::warn!("decode {}: {e}", path.display());
        friendly(&e)
    })?;
    drop(data);
    let t_dec = t0.elapsed();
    let preview = if full.width > TILE_THRESHOLD || full.height > TILE_THRESHOLD {
        Some(resample::box_downscale_to_fit(&full, PREVIEW_MAX))
    } else {
        None
    };
    let mut img = DecodedImage { full, icc, color_managed: false, anim, preview, format, file_size, decode_ms: 0.0, provisional: false };
    color.apply(&mut img);
    if let Some(frames) = img.anim.as_mut() {
        // 第 0 帧与 full 同步（full 已做过色彩转换）
        frames[0].0.pixels.clone_from(&img.full.pixels);
    }
    let decode_ms = t0.elapsed().as_secs_f32() * 1000.0;
    img.decode_ms = decode_ms;
    log::info!(
        "decoded {} ({}x{} {format}) in {decode_ms:.1} ms [read {:?}, decode {:?}, preview {:?}]",
        path.display(),
        img.full.width,
        img.full.height,
        t_read,
        t_dec - t_read,
        t0.elapsed() - t_dec
    );
    Ok(img)
}

/// 把底层解码器的英文错误转成用户能看懂的说明（详细信息写日志）
fn friendly(e: &str) -> String {
    let l = e.to_ascii_lowercase();
    if l.contains("not enough bytes") || l.contains("unexpected eof") || l.contains("truncated") || l.contains("no more data") {
        crate::i18n::tr("文件不完整或已损坏（可能下载 / 复制没有完成）").into()
    } else if e.contains("不支持") || e.contains("未対応") || l.contains("unsupported") {
        crate::tf!("暂不支持这种格式。{0}", e)
    } else {
        crate::tf!("文件已损坏或格式异常。{0}", e)
    }
}

pub struct Decoded {
    pub rgba: Rgba,
    pub format: &'static str,
    pub icc: Option<Vec<u8>>,
    pub anim: Option<Vec<(Rgba, u32)>>,
}

impl Decoded {
    fn still(rgba: Rgba, format: &'static str, icc: Option<Vec<u8>>) -> Self {
        Self { rgba, format, icc, anim: None }
    }
}

pub fn decode_bytes(data: &[u8]) -> Result<Decoded, String> {
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return jpeg::decode(data).map(|(rgba, icc)| Decoded::still(rgba, "JPEG", icc));
    }
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        if is_apng(data)
            && let Ok(d) = animated::decode(data, image::ImageFormat::Png)
        {
            return Ok(d);
        }
        return png_dec::decode(data).map(|(rgba, icc)| Decoded::still(rgba, "PNG", icc));
    }
    match decode_generic(data) {
        Ok(d) => Ok(d),
        #[cfg(windows)]
        Err(e) => wic::decode(data).map(|rgba| Decoded::still(rgba, "WIC", None)).map_err(|we| crate::tf!("{0}；WIC：{1}", e, we)),
        #[cfg(not(windows))]
        Err(e) => Err(e),
    }
}

/// acTL 必须出现在 IDAT 之前
fn is_apng(data: &[u8]) -> bool {
    let mut i = 8;
    while i + 8 <= data.len() {
        let len = u32::from_be_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
        match &data[i + 4..i + 8] {
            b"acTL" => return true,
            b"IDAT" => return false,
            _ => i += 12 + len,
        }
    }
    false
}

fn decode_generic(data: &[u8]) -> Result<Decoded, String> {
    use image::ImageFormat as F;
    let fmt = image::guess_format(data).map_err(|_| crate::i18n::tr("不支持的图片格式").to_string())?;
    if matches!(fmt, F::Gif | F::WebP)
        && let Ok(d) = animated::decode(data, fmt)
    {
        return Ok(d);
    }
    let name = match fmt {
        F::WebP => "WebP",
        F::Gif => "GIF",
        F::Bmp => "BMP",
        F::Tiff => "TIFF",
        F::Ico => "ICO",
        _ => "Image",
    };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(data), fmt);
    reader.no_limits();
    let img = reader.decode().map_err(|e| crate::tf!("{0} 解码失败: {1}", name, e))?;
    let rgba = img.into_rgba8();
    let (width, height) = rgba.dimensions();
    Ok(Decoded::still(Rgba { width, height, pixels: rgba.into_raw() }, name, None))
}
