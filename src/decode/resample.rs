//! 高质量缩小：整数倍盒式（面积平均）降采样，rayon 并行，按输出行切分。

use super::Rgba;
use rayon::prelude::*;

pub fn box_downscale_to_fit(src: &Rgba, max_side: u32) -> Rgba {
    let longest = src.width.max(src.height);
    let k = longest.div_ceil(max_side).max(1) as usize;
    box_downscale(src, k)
}

pub fn box_downscale(src: &Rgba, k: usize) -> Rgba {
    let (w, h) = (src.width as usize, src.height as usize);
    let (dw, dh) = (w.div_ceil(k), h.div_ceil(k));
    let mut out = vec![0u8; dw * dh * 4];
    out.par_chunks_mut(dw * 4).enumerate().for_each(|(dy, row)| {
        let y0 = dy * k;
        let y1 = (y0 + k).min(h);
        let mut acc = vec![0u32; dw * 4];
        let mut cnt = vec![0u32; dw];
        for y in y0..y1 {
            let line = &src.pixels[y * w * 4..(y + 1) * w * 4];
            for (dx, (a, c)) in acc.chunks_exact_mut(4).zip(cnt.iter_mut()).enumerate() {
                let x0 = dx * k;
                let x1 = (x0 + k).min(w);
                for p in line[x0 * 4..x1 * 4].chunks_exact(4) {
                    a[0] += p[0] as u32;
                    a[1] += p[1] as u32;
                    a[2] += p[2] as u32;
                    a[3] += p[3] as u32;
                }
                *c += (x1 - x0) as u32;
            }
        }
        for (d, (a, &c)) in row.chunks_exact_mut(4).zip(acc.chunks_exact(4).zip(cnt.iter())) {
            let half = c / 2;
            for i in 0..4 {
                d[i] = ((a[i] + half) / c) as u8;
            }
        }
    });
    Rgba { width: dw as u32, height: dh as u32, pixels: out }
}
