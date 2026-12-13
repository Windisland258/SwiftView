//! 动图：GIF / 动态 WebP / APNG，全部帧预合成为 RGBA，交给 UI 线程按帧时长播放。

use super::{Decoded, Rgba};
use image::{AnimationDecoder, ImageFormat};
use std::io::Cursor;

/// 动图总像素内存上限，超出只显示首帧
const MAX_BYTES: usize = 1 << 30;

pub fn decode(data: &[u8], fmt: ImageFormat) -> Result<Decoded, String> {
    let (frames, name): (image::Frames, &'static str) = match fmt {
        ImageFormat::Gif => {
            let d = image::codecs::gif::GifDecoder::new(Cursor::new(data)).map_err(|e| e.to_string())?;
            (d.into_frames(), "GIF")
        }
        ImageFormat::WebP => {
            let d = image::codecs::webp::WebPDecoder::new(Cursor::new(data)).map_err(|e| e.to_string())?;
            if !d.has_animation() {
                return Err("not animated".into());
            }
            (d.into_frames(), "WebP")
        }
        ImageFormat::Png => {
            let d = image::codecs::png::PngDecoder::new(Cursor::new(data)).map_err(|e| e.to_string())?;
            (d.apng().map_err(|e| e.to_string())?.into_frames(), "APNG")
        }
        _ => return Err("unsupported".into()),
    };
    let mut out: Vec<(Rgba, u32)> = Vec::new();
    let mut total = 0usize;
    for f in frames {
        let f = f.map_err(|e| e.to_string())?;
        let (n, d) = f.delay().numer_denom_ms();
        let ms = n.checked_div(d).unwrap_or(100);
        let ms = if ms < 20 { 100 } else { ms }; // 浏览器惯例：过小的延时按 100ms
        let buf = f.into_buffer();
        let (w, h) = buf.dimensions();
        total += buf.len();
        out.push((Rgba { width: w, height: h, pixels: buf.into_raw() }, ms));
        if total > MAX_BYTES {
            break;
        }
    }
    if out.is_empty() {
        return Err(crate::i18n::tr("没有帧").into());
    }
    let first = Rgba { width: out[0].0.width, height: out[0].0.height, pixels: out[0].0.pixels.clone() };
    let anim = if out.len() > 1 { Some(out) } else { None };
    Ok(Decoded { rgba: first, format: name, icc: None, anim })
}
