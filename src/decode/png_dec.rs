use super::Rgba;
use png::{BitDepth, ColorType, Transformations};
use rayon::prelude::*;

pub fn decode(data: &[u8]) -> Result<(Rgba, Option<Vec<u8>>), String> {
    let mut dec = png::Decoder::new_with_limits(std::io::Cursor::new(data), png::Limits { bytes: usize::MAX });
    // 调色板展开 + 16bit 降到 8bit
    dec.set_transformations(Transformations::normalize_to_color8());
    dec.ignore_checksums(true);
    let mut reader = dec.read_info().map_err(|e| crate::tf!("PNG 头解析失败: {0}", e))?;
    let icc = reader.info().icc_profile.as_ref().map(|c| c.to_vec());
    let size = reader.output_buffer_size().ok_or(crate::i18n::tr("PNG 尺寸溢出"))?;
    let mut buf = vec![0u8; size];
    let info = reader.next_frame(&mut buf).map_err(|e| crate::tf!("PNG 解码失败: {0}", e))?;
    debug_assert_eq!(info.bit_depth, BitDepth::Eight);
    let (w, h) = (info.width, info.height);
    buf.truncate(info.buffer_size());
    let px = w as usize * h as usize;
    let pixels = match info.color_type {
        ColorType::Rgba => buf,
        ColorType::Rgb => expand(&buf, px, 3, |s, d| {
            d[..3].copy_from_slice(s);
            d[3] = 255;
        }),
        ColorType::Grayscale => expand(&buf, px, 1, |s, d| {
            d.copy_from_slice(&[s[0], s[0], s[0], 255]);
        }),
        ColorType::GrayscaleAlpha => expand(&buf, px, 2, |s, d| {
            d.copy_from_slice(&[s[0], s[0], s[0], s[1]]);
        }),
        ColorType::Indexed => return Err(crate::i18n::tr("PNG 调色板未展开").into()),
    };
    Ok((Rgba { width: w, height: h, pixels }, icc))
}

fn expand(src: &[u8], px: usize, n: usize, f: impl Fn(&[u8], &mut [u8]) + Sync) -> Vec<u8> {
    let mut out = vec![0u8; px * 4];
    const CHUNK: usize = 1 << 16;
    out.par_chunks_mut(CHUNK * 4)
        .zip(src.par_chunks(CHUNK * n))
        .for_each(|(d, s)| {
            for (dp, sp) in d.chunks_exact_mut(4).zip(s.chunks_exact(n)) {
                f(sp, dp);
            }
        });
    out
}
