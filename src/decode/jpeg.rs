use super::{Rgba, orient};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

pub fn decode(data: &[u8]) -> Result<(Rgba, Option<Vec<u8>>), String> {
    let opts = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGBA)
        .set_max_width(u16::MAX as usize)
        .set_max_height(u16::MAX as usize)
        .set_strict_mode(false);
    let mut dec = JpegDecoder::new_with_options(ZCursor::new(data), opts);
    dec.decode_headers().map_err(|e| crate::tf!("JPEG 头解析失败: {0}", format!("{:?}", e)))?;
    let (w, h) = dec.dimensions().ok_or(crate::i18n::tr("JPEG 尺寸未知"))?;
    let orientation = dec.exif().map_or(1, |e| orient::exif_orientation(e));
    let icc = dec.icc_profile().filter(|v| !v.is_empty());
    let pixels = dec.decode().map_err(|e| crate::tf!("JPEG 解码失败: {0}", format!("{:?}", e)))?;
    let img = Rgba { width: w as u32, height: h as u32, pixels };
    Ok((orient::apply(img, orientation), icc))
}

/// 只解析文件头：返回 (宽, 高, EXIF 方向)
pub fn probe(data: &[u8]) -> Option<(u32, u32, u8)> {
    let opts = DecoderOptions::default().set_max_width(u16::MAX as usize).set_max_height(u16::MAX as usize);
    let mut dec = JpegDecoder::new_with_options(ZCursor::new(data), opts);
    dec.decode_headers().ok()?;
    let (w, h) = dec.dimensions()?;
    let o = dec.exif().map_or(1, |e| orient::exif_orientation(e));
    Some((w as u32, h as u32, o))
}
