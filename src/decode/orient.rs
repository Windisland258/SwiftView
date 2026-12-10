//! EXIF Orientation 解析与像素转正。

use super::Rgba;
use rayon::prelude::*;

/// 从 EXIF（可带或不带 "Exif\0\0" 前缀）读取 0x0112 Orientation，失败返回 1。
pub fn exif_orientation(exif: &[u8]) -> u8 {
    let d = exif.strip_prefix(b"Exif\0\0").unwrap_or(exif);
    if d.len() < 8 {
        return 1;
    }
    let le = match &d[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return 1,
    };
    let u16_at = |o: usize| -> Option<u16> {
        let b = d.get(o..o + 2)?;
        Some(if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) })
    };
    let u32_at = |o: usize| -> Option<u32> {
        let b = d.get(o..o + 4)?;
        let a = [b[0], b[1], b[2], b[3]];
        Some(if le { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) })
    };
    let Some(ifd) = u32_at(4).map(|v| v as usize) else { return 1 };
    let Some(n) = u16_at(ifd) else { return 1 };
    for i in 0..n as usize {
        let e = ifd + 2 + i * 12;
        if u16_at(e) == Some(0x0112) {
            return u16_at(e + 8).map_or(1, |v| v.clamp(1, 8) as u8);
        }
    }
    1
}

/// 按 EXIF 方向转正。2..=8 之外原样返回。
pub fn apply(img: Rgba, o: u8) -> Rgba {
    if !(2..=8).contains(&o) {
        return img;
    }
    let (w, h) = (img.width as usize, img.height as usize);
    let swap = o >= 5;
    let (dw, dh) = if swap { (h, w) } else { (w, h) };
    let src = &img.pixels;
    let mut out = vec![0u8; dw * dh * 4];
    out.par_chunks_mut(dw * 4).enumerate().for_each(|(y, row)| {
        for x in 0..dw {
            // 目标 (x,y) 对应源坐标
            let (sx, sy) = match o {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                8 => (w - 1 - y, x),
                _ => unreachable!(),
            };
            let si = (sy * w + sx) * 4;
            row[x * 4..x * 4 + 4].copy_from_slice(&src[si..si + 4]);
        }
    });
    Rgba { width: dw as u32, height: dh as u32, pixels: out }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rotate_6_is_cw90() {
        // 2x1: [A B] -> 1x2: [A; B]... 方向6 = 顺时针 90°
        let img = Rgba { width: 2, height: 1, pixels: vec![1, 1, 1, 1, 2, 2, 2, 2] };
        let r = apply(img, 6);
        assert_eq!((r.width, r.height), (1, 2));
        assert_eq!(r.pixels, vec![1, 1, 1, 1, 2, 2, 2, 2]);
        let img = Rgba { width: 1, height: 2, pixels: vec![1, 1, 1, 1, 2, 2, 2, 2] };
        let r = apply(img, 6);
        assert_eq!((r.width, r.height), (2, 1));
        assert_eq!(r.pixels, vec![2, 2, 2, 2, 1, 1, 1, 1]);
    }
    #[test]
    fn parse_orientation() {
        let mut d = b"Exif\0\0II*\0\x08\0\0\0\x01\0".to_vec();
        d.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
        assert_eq!(exif_orientation(&d), 6);
    }
}
