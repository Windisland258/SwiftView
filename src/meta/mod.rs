//! Metadata 读取：基础信息、EXIF、ICC 名称、PNG/JPEG 文本块，以及
//! Stable Diffusion (A1111/Forge) / ComfyUI / NovelAI 生成参数解析。
//! 在后台线程调用，不阻塞 UI。

mod ai;
pub mod icc;
pub mod media;
mod text;

pub use ai::AiMeta;

use crate::decode::DecodedImage;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub struct Metadata {
    pub path: PathBuf,
    pub basic: Vec<(&'static str, String)>,
    pub exif: Vec<(&'static str, String)>,
    pub ai: Option<AiMeta>,
    /// 其他文本块（键, 值），已排除被 AI 解析消费的块
    pub texts: Vec<(String, String)>,
    pub video: Vec<(&'static str, String)>,
    pub audio: Vec<(&'static str, String)>,
}

pub fn read(path: &Path, img: Option<&DecodedImage>) -> Metadata {
    let mut basic = Vec::new();
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    basic.push((crate::i18n::tr("文件名"), name));
    if let Some(dir) = path.parent() {
        basic.push((crate::i18n::tr("位置§文件"), dir.display().to_string()));
    }
    let video = crate::video::is_video_path(path);
    let media = if video { media::read(path) } else { media::MediaInfo::default() };
    if video {
        if let Some((w, h)) = media.native.or(img.map(|i| (i.width(), i.height()))) {
            basic.push((crate::i18n::tr("分辨率"), format!("{w} × {h}")));
        }
        basic.push((crate::i18n::tr("格式"), path.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default()));
        if let Some(d) = media.duration {
            basic.push((crate::i18n::tr("时长"), crate::shot::clock(d)));
            if let Ok(md) = std::fs::metadata(path)
                && d > 0.0
            {
                basic.push((crate::i18n::tr("总码率"), media::fmt_bitrate(md.len() as f64 * 8.0 / d)));
            }
        }
    } else if let Some(img) = img {
        let (w, h) = (img.width(), img.height());
        basic.push((crate::i18n::tr("分辨率"), format!("{w} × {h}")));
        basic.push((crate::i18n::tr("像素总量"), format!("{:.1} MP", w as f64 * h as f64 / 1e6)));
        basic.push((crate::i18n::tr("格式"), crate::i18n::tr(img.format).to_string()));
    }
    if let Some(img) = img.filter(|i| i.format != "视频") {
        let icc_name = img.icc.as_deref().and_then(icc::description);
        let color = match (&img.icc, icc_name) {
            (Some(_), Some(n)) => n,
            (Some(_), None) => crate::i18n::tr("内嵌 ICC（未命名）").into(),
            (None, _) => crate::i18n::tr("sRGB（无内嵌 ICC）").into(),
        };
        basic.push((crate::i18n::tr("色彩配置"), color));
        basic.push((crate::i18n::tr("色彩管理"), if img.color_managed { crate::i18n::tr("已转换到显示器") } else { crate::i18n::tr("未转换") }.into()));
    }
    if let Ok(md) = std::fs::metadata(path) {
        basic.push((crate::i18n::tr("文件大小"), crate::tf!("{0}（{1} 字节）", crate::util::format_size(md.len()), group(md.len()))));
        if let Ok(t) = md.created() {
            basic.push((crate::i18n::tr("创建时间"), fmt_time(t)));
        }
        if let Ok(t) = md.modified() {
            basic.push((crate::i18n::tr("修改时间"), fmt_time(t)));
        }
    }

    let (exif, user_comment) = if video { Default::default() } else { read_exif(path) };
    let mut texts = if video { Vec::new() } else { text::read_text_chunks(path) };
    if let Some(uc) = user_comment {
        texts.push(("UserComment".into(), uc));
    }
    let ai = ai::detect(&mut texts);
    Metadata { path: path.to_path_buf(), basic, exif, ai, texts, video: media.video, audio: media.audio }
}

fn group(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn fmt_time(t: SystemTime) -> String {
    let dt: chrono::DateTime<chrono::Local> = t.into();
    dt.format("%Y-%m-%d %H:%M:%S").to_string()
}

fn read_exif(path: &Path) -> (Vec<(&'static str, String)>, Option<String>) {
    use exif::{In, Tag};
    let Ok(f) = std::fs::File::open(path) else { return (vec![], None) };
    let mut r = std::io::BufReader::new(f);
    let Ok(ex) = exif::Reader::new().read_from_container(&mut r) else { return (vec![], None) };
    let get = |t: Tag| ex.get_field(t, In::PRIMARY).map(|f| f.display_value().with_unit(&ex).to_string());
    let mut out = Vec::new();
    let mut push = |label: &'static str, v: Option<String>| {
        if let Some(v) = v.map(|v| v.trim_matches('"').trim().to_string()).filter(|v| !v.is_empty()) {
            out.push((label, v));
        }
    };
    push(crate::i18n::tr("相机品牌"), get(Tag::Make));
    push(crate::i18n::tr("相机型号"), get(Tag::Model));
    push(crate::i18n::tr("镜头"), get(Tag::LensModel));
    push(crate::i18n::tr("焦距"), get(Tag::FocalLength));
    push(crate::i18n::tr("等效焦距"), get(Tag::FocalLengthIn35mmFilm));
    push(crate::i18n::tr("光圈"), get(Tag::FNumber));
    push(crate::i18n::tr("快门"), get(Tag::ExposureTime));
    push("ISO", get(Tag::PhotographicSensitivity));
    push(crate::i18n::tr("曝光补偿"), get(Tag::ExposureBiasValue));
    push(crate::i18n::tr("拍摄时间"), get(Tag::DateTimeOriginal));
    push(crate::i18n::tr("闪光灯"), get(Tag::Flash));
    push(crate::i18n::tr("白平衡"), get(Tag::WhiteBalance));
    push(crate::i18n::tr("测光模式"), get(Tag::MeteringMode));
    push(crate::i18n::tr("方向"), get(Tag::Orientation));
    push(crate::i18n::tr("软件"), get(Tag::Software));
    push(crate::i18n::tr("作者"), get(Tag::Artist));

    let uc = ex.get_field(Tag::UserComment, In::PRIMARY).and_then(|f| match &f.value {
        exif::Value::Undefined(b, _) => decode_user_comment(b),
        exif::Value::Ascii(v) => v.first().map(|s| String::from_utf8_lossy(s).to_string()),
        _ => None,
    });
    (out, uc.filter(|s| !s.trim().is_empty()))
}

/// EXIF UserComment：前 8 字节为字符集标识。SD WebUI 写入的是 "UNICODE\0" + UTF-16。
fn decode_user_comment(b: &[u8]) -> Option<String> {
    if b.len() < 8 {
        return None;
    }
    let (head, body) = b.split_at(8);
    let s = if head.starts_with(b"UNICODE") {
        // 大小端判断：ASCII 文本的 UTF-16 中偶数位为 0 → BE
        let be = body.len() >= 2 && body[0] == 0 && body[1] != 0;
        let u: Vec<u16> = body
            .chunks_exact(2)
            .map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) })
            .collect();
        String::from_utf16_lossy(&u)
    } else {
        String::from_utf8_lossy(body).to_string()
    };
    Some(s.trim_end_matches('\0').to_string())
}
