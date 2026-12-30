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

/// 分块读整个文件；每块之前问一次 `go`，返回 false 就中途放弃（得到 None）。
/// 快速连翻时，翻过去的几十 MB 不再读完，硬盘立刻让给眼前这张。
pub fn read_file_with(path: &Path, go: &mut dyn FnMut() -> bool) -> Result<Option<Vec<u8>>, String> {
    use std::io::Read;
    const CHUNK: u64 = 1 << 20;
    let err = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => crate::i18n::tr("文件不存在或已被移走").to_string(),
        std::io::ErrorKind::PermissionDenied => crate::i18n::tr("没有读取权限").to_string(),
        _ => crate::tf!("读取失败：{0}", e),
    };
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.custom_flags(0x0800_0000); // FILE_FLAG_SEQUENTIAL_SCAN：让系统多预读，机械硬盘上更连贯
    }
    let mut f = o.open(path).map_err(err)?;
    let len = f.metadata().map_or(0, |m| m.len());
    let mut data = Vec::with_capacity(len as usize + 1);
    loop {
        if !go() {
            return Ok(None);
        }
        if (&mut f).take(CHUNK).read_to_end(&mut data).map_err(err)? == 0 {
            break;
        }
    }
    if data.is_empty() {
        return Err(crate::i18n::tr("文件是空的（0 字节）").into());
    }
    Ok(Some(data))
}

pub fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    read_file_with(path, &mut || true).map(Option::unwrap_or_default)
}

/// 小于这个大小的文件很快就能读完，不值得先找预览
const EARLY_MIN_BYTES: u64 = 4 << 20;

/// 大文件还没读完时先顶上的小图：系统缩略图缓存（资源管理器里看过的基本都有）→ 相机写在文件里的大预览。
/// 都没有就返回 None，等整图。
pub fn early_preview(path: &Path, color: &crate::color::ColorCtx) -> Option<DecodedImage> {
    if crate::video::is_video_path(path) {
        return None;
    }
    let file_size = std::fs::metadata(path).ok()?.len();
    if file_size < EARLY_MIN_BYTES {
        return None;
    }
    let t = Instant::now();
    let (w, h) = crate::probe::dimensions(path)?;
    // 比例对不上的（带黑边的相机小图）不用，免得换成原图时画面跳一下
    let same_shape = |i: &Rgba| {
        let (a, b) = (w as f32 / h as f32, i.width as f32 / i.height as f32);
        (a / b - 1.0).abs() < 0.02
    };
    #[cfg(windows)]
    let sys = shellthumb::cached(path, 1024).filter(|i| i.width.max(i.height) >= 240 && same_shape(i));
    #[cfg(not(windows))]
    let sys: Option<Rgba> = None;
    let small = match sys {
        Some(i) if i.width.max(i.height) >= 700 => i,
        sys => mpf_preview(path).filter(same_shape).or(sys)?,
    };
    let format = match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("png") => "PNG",
        Some("webp") => "WebP",
        Some("tif" | "tiff") => "TIFF",
        Some("bmp") => "BMP",
        Some("gif") => "GIF",
        _ => "JPEG",
    };
    let mut img = DecodedImage {
        full: Rgba { width: w, height: h, pixels: Vec::new() },
        icc: None,
        color_managed: false,
        anim: None,
        preview: Some(small),
        format,
        file_size,
        decode_ms: 0.0,
        provisional: true,
    };
    color.apply(&mut img);
    img.decode_ms = t.elapsed().as_secs_f32() * 1000.0;
    log::info!("先出预览 {:?}，{:.0} ms", img.preview.as_ref().map(|p| (p.width, p.height)), img.decode_ms);
    Some(img)
}

/// 文件里自带的大预览（只读文件头和那一段），已转正
pub fn mpf_preview(path: &Path) -> Option<Rgba> {
    let head = read_range(path, 0, 256 * 1024)?;
    let emb = embedded::scan(&head);
    let (off, len) = emb.mpf_preview?;
    let data = read_range(path, off, len as usize)?;
    let (img, _) = jpeg::decode(&data).ok()?;
    if img.width.max(img.height) < 640 {
        return None;
    }
    // 预览自己带 EXIF 时 decode 已按它旋转；否则按主图方向
    let own_exif = embedded::scan(&data[..data.len().min(64 * 1024)]).orientation != 1;
    Some(if own_exif { img } else { orient::apply(img, emb.orientation) })
}

pub fn read_range(path: &Path, off: u64, len: usize) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    if off > 0 {
        f.seek(SeekFrom::Start(off)).ok()?;
    }
    let mut buf = Vec::with_capacity(len);
    f.take(len as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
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
