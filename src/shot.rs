//! 视频截图（带时间轴 / 纯净）与标记 CSV 导出。都在后台线程里跑，不碰界面线程。

use crate::decode::Rgba;
use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Clone)]
pub struct ShotOpts {
    /// 0 = 视频旁的 _screenshots 文件夹，1 = 视频同目录，2 = 自定义
    pub place: u8,
    pub custom_dir: String,
    pub jpg: bool,
}

pub fn out_dir(video: &Path, o: &ShotOpts) -> PathBuf {
    let parent = video.parent().map(Path::to_path_buf).unwrap_or_default();
    match o.place {
        1 => parent,
        2 if !o.custom_dir.trim().is_empty() => PathBuf::from(o.custom_dir.trim()),
        _ => parent.join("_screenshots"),
    }
}

/// 00h12m34s560ms
pub fn stamp(t: f64) -> String {
    let ms = (t.max(0.0) * 1000.0).round() as u64;
    format!("{:02}h{:02}m{:02}s{:03}ms", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// 00:12:34.560
pub fn clock(t: f64) -> String {
    let ms = (t.max(0.0) * 1000.0).round() as u64;
    format!("{:02}:{:02}:{:02}.{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

pub struct ShotJob {
    pub video: PathBuf,
    pub pos: f64,
    pub duration: f64,
    pub marked: bool,
    pub markers: Vec<f64>,
    pub opts: ShotOpts,
}

/// 后台线程里调用：画叠加层（如需要）并写盘，返回输出路径
pub fn save(job: &ShotJob, mut img: Rgba) -> Result<PathBuf, String> {
    let dir = out_dir(&job.video, &job.opts);
    std::fs::create_dir_all(&dir).map_err(|e| crate::tf!("无法创建截图文件夹 {0}：{1}", dir.display(), e))?;
    let stem = job.video.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "video".into());
    let ext = if job.opts.jpg { "jpg" } else { "png" };
    let tag = if job.marked { "_marked" } else { "" };
    let base = format!("{stem}_{}{tag}", stamp(job.pos));
    let mut out = dir.join(format!("{base}.{ext}"));
    let mut n = 2;
    while out.exists() {
        out = dir.join(format!("{base}_{n}.{ext}"));
        n += 1;
    }
    if job.marked {
        let name = job.video.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        draw_overlay(&mut img, job.pos, job.duration, &name, &job.markers);
    }
    let r = if job.opts.jpg {
        let rgb: Vec<u8> = img.pixels.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        std::fs::File::create(&out).map_err(|e| e.to_string()).and_then(|f| {
            let mut w = std::io::BufWriter::new(f);
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut w, 95)
                .encode(&rgb, img.width, img.height, image::ExtendedColorType::Rgb8)
                .map_err(|e| e.to_string())
        })
    } else {
        image::save_buffer_with_format(&out, &img.pixels, img.width, img.height, image::ExtendedColorType::Rgba8, image::ImageFormat::Png)
            .map_err(|e| e.to_string())
    };
    r.map(|_| out.clone()).map_err(|e| crate::tf!("截图保存失败：{0}（{1}）", e, out.display()))
}

// ───────────────────────── 时间轴叠加层 ─────────────────────────

fn font_bytes() -> Option<&'static [u8]> {
    static F: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    F.get_or_init(|| crate::fonts::candidates(crate::i18n::Lang::Zh).into_iter().flatten().find_map(|p| std::fs::read(p).ok())).as_deref()
}

const RED: [u8; 3] = [0xFF, 0x3B, 0x30];
const AMBER: [u8; 3] = [0xFF, 0xC8, 0x57];
const WHITE: [u8; 3] = [0xFF, 0xFF, 0xFF];

struct Canvas<'a> {
    px: &'a mut [u8],
    w: i32,
    h: i32,
}

impl Canvas<'_> {
    #[inline]
    fn blend(&mut self, x: i32, y: i32, c: [u8; 3], a: f32) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h || a <= 0.0 {
            return;
        }
        let i = (y as usize * self.w as usize + x as usize) * 4;
        let a = a.min(1.0);
        for (k, ck) in c.iter().take(3).enumerate() {
            let d = self.px[i + k] as f32;
            self.px[i + k] = (d + (*ck as f32 - d) * a).round() as u8;
        }
        self.px[i + 3] = 255;
    }

    /// 抗锯齿矩形（坐标可为小数）
    fn rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: [u8; 3], a: f32) {
        for y in y0.floor() as i32..y1.ceil() as i32 {
            let cy = ((y as f32 + 1.0).min(y1) - (y as f32).max(y0)).clamp(0.0, 1.0);
            for x in x0.floor() as i32..x1.ceil() as i32 {
                let cx = ((x as f32 + 1.0).min(x1) - (x as f32).max(x0)).clamp(0.0, 1.0);
                self.blend(x, y, c, a * cx * cy);
            }
        }
    }

    fn circle(&mut self, cx: f32, cy: f32, r: f32, c: [u8; 3], a: f32) {
        for y in (cy - r - 1.0) as i32..=(cy + r + 1.0) as i32 {
            for x in (cx - r - 1.0) as i32..=(cx + r + 1.0) as i32 {
                let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
                self.blend(x, y, c, a * (r + 0.5 - d).clamp(0.0, 1.0));
            }
        }
    }

    fn text_width(font: &FontRef, px: f32, s: &str) -> f32 {
        let f = font.as_scaled(PxScale::from(px));
        let mut w = 0.0;
        let mut prev = None;
        for ch in s.chars() {
            let id = f.glyph_id(ch);
            if let Some(p) = prev {
                w += f.kern(p, id);
            }
            w += f.h_advance(id);
            prev = Some(id);
        }
        w
    }

    fn text(&mut self, font: &FontRef, px: f32, x: f32, baseline: f32, s: &str, c: [u8; 3], a: f32) {
        let f = font.as_scaled(PxScale::from(px));
        let mut pen = x;
        let mut prev = None;
        for ch in s.chars() {
            let id = f.glyph_id(ch);
            if let Some(p) = prev {
                pen += f.kern(p, id);
            }
            let g = id.with_scale_and_position(PxScale::from(px), ab_glyph::point(pen, baseline));
            pen += f.h_advance(id);
            prev = Some(id);
            if let Some(o) = font.outline_glyph(g) {
                let b = o.px_bounds();
                o.draw(|gx, gy, cov| self.blend(b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32, c, a * cov));
            }
        }
    }
}

/// 截断到指定宽度，超出时中间用省略号
fn fit(font: &FontRef, px: f32, s: &str, max: f32) -> String {
    if Canvas::text_width(font, px, s) <= max {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let mut keep = chars.len();
    while keep > 4 {
        keep -= 1;
        let head = keep / 2;
        let tail = keep - head;
        let t: String = chars[..head].iter().chain(['…'].iter()).chain(chars[chars.len() - tail..].iter()).collect();
        if Canvas::text_width(font, px, &t) <= max {
            return t;
        }
    }
    "…".into()
}

pub fn draw_overlay(img: &mut Rgba, pos: f64, duration: f64, name: &str, markers: &[f64]) {
    let (w, h) = (img.width as i32, img.height as i32);
    if w < 64 || h < 64 {
        return;
    }
    // 以 1080p 为基准按短边缩放
    let s = (w.min(h) as f32 / 1080.0).max(0.45);
    let mut cv = Canvas { px: &mut img.pixels, w, h };
    let (wf, hf) = (w as f32, h as f32);

    // 底部渐暗
    let strip = (150.0 * s).min(hf * 0.4);
    let top = hf - strip;
    for y in top as i32..h {
        let k = ((y as f32 - top) / strip).clamp(0.0, 1.0);
        let a = 0.78 * k * k * (3.0 - 2.0 * k);
        for x in 0..w {
            cv.blend(x, y, [0, 0, 0], a);
        }
    }

    // 进度尺
    let margin = 44.0 * s;
    let (x0, x1) = (margin, wf - margin);
    let ry = hf - 40.0 * s;
    let th = (4.0 * s).max(2.0);
    let frac = if duration > 0.0 { (pos / duration).clamp(0.0, 1.0) as f32 } else { 0.0 };
    let px = x0 + (x1 - x0) * frac;
    cv.rect(x0, ry - th / 2.0, x1, ry + th / 2.0, WHITE, 0.28);
    cv.rect(x0, ry - th / 2.0, px, ry + th / 2.0, WHITE, 0.85);
    // 十等分刻度
    for i in 0..=10 {
        let x = x0 + (x1 - x0) * i as f32 / 10.0;
        cv.rect(x - 0.75 * s, ry + th / 2.0 + 3.0 * s, x + 0.75 * s, ry + th / 2.0 + 9.0 * s, WHITE, 0.4);
    }
    if duration > 0.0 {
        for m in markers {
            let x = x0 + (x1 - x0) * (m / duration).clamp(0.0, 1.0) as f32;
            cv.circle(x, ry, 4.5 * s, AMBER, 0.95);
        }
    }
    // 红色播放头
    cv.rect(px - 1.5 * s, ry - 13.0 * s, px + 1.5 * s, ry + 13.0 * s, RED, 1.0);
    cv.circle(px, ry, 7.5 * s, RED, 1.0);
    cv.circle(px, ry, 3.0 * s, WHITE, 1.0);

    // 文字
    let Some(bytes) = font_bytes() else { return };
    let Ok(font) = FontRef::try_from_slice_and_index(bytes, 0) else { return };
    let base = ry - 26.0 * s;
    let big = 34.0 * s;
    let small = 24.0 * s;
    let t = clock(pos);
    cv.text(&font, big, x0, base, &t, WHITE, 1.0);
    let tw = Canvas::text_width(&font, big, &t);
    if duration > 0.0 {
        cv.text(&font, small, x0 + tw + 10.0 * s, base, &format!("/ {}", clock(duration)), WHITE, 0.6);
    }
    let room = (x1 - x0) * 0.5;
    let n = fit(&font, small, name, room);
    let nw = Canvas::text_width(&font, small, &n);
    cv.text(&font, small, x1 - nw, base, &n, WHITE, 0.85);
}

// ───────────────────────── CSV ─────────────────────────

/// HH:MM:SS:FF（按整数帧率取帧号）
pub fn timecode(t: f64, fps: f64) -> String {
    let nominal = fps.round().max(1.0) as u64;
    let frames = (t.max(0.0) * fps).round() as u64;
    let secs = frames / nominal;
    format!("{:02}:{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60, frames % nominal)
}

pub fn video_fps(_video: &Path) -> f64 {
    #[cfg(windows)]
    if let Some(f) = crate::decode::shellthumb::frame_rate(_video)
        && f > 1.0
    {
        return f;
    }
    30.0
}

/// 生成 Premiere 风格的标记 CSV（UTF-8 BOM），写到视频旁边
pub fn export_csv(video: &Path, markers: &[f64], fps: f64) -> Result<PathBuf, String> {
    let stem = video.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "video".into());
    let out = video.with_file_name(format!("{stem}_markers.csv"));
    let mut s = String::from("\u{feff}Marker Name,Description,In,Out,Duration,Marker Type,Seconds,Frame\r\n");
    for (i, t) in markers.iter().enumerate() {
        let tc = timecode(*t, fps);
        s.push_str(&format!(
            "Marker {},,{tc},{tc},{},Comment,{:.3},{}\r\n",
            i + 1,
            timecode(0.0, fps),
            t,
            (t * fps).floor() as u64
        ));
    }
    std::fs::write(&out, s).map_err(|e| crate::tf!("导出失败：{0}（{1}）", e, out.display()))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_codes() {
        assert_eq!(stamp(754.56), "00h12m34s560ms");
        assert_eq!(clock(3723.5), "01:02:03.500");
        assert_eq!(timecode(1.5, 30.0), "00:00:01:15");
        assert_eq!(timecode(61.0, 29.97), "00:01:00:28");
    }

    #[test]
    fn overlay_draws() {
        let mut img = Rgba { width: 640, height: 360, pixels: vec![128; 640 * 360 * 4] };
        draw_overlay(&mut img, 12.0, 60.0, "测试视频.mp4", &[5.0, 30.0]);
        // 播放头位置是红色
        let x = (44.0 * 0.45f32 + (640.0 - 88.0 * 0.45) * 0.2) as usize;
        let y = (360.0 - 40.0 * 0.45 - 10.0 * 0.45) as usize;
        let i = (y * 640 + x) * 4;
        assert!(img.pixels[i] > 200 && img.pixels[i + 1] < 120, "{:?}", &img.pixels[i..i + 4]);
    }
}

#[cfg(test)]
mod preview {
    /// 手动看效果：cargo test --release shot_preview -- --ignored
    #[test]
    #[ignore]
    fn shot_preview() {
        let (w, h) = (1920u32, 1080u32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                px[i] = (40 + x * 120 / w) as u8;
                px[i + 1] = (70 + y * 100 / h) as u8;
                px[i + 2] = 150;
                px[i + 3] = 255;
            }
        }
        let mut img = super::Rgba { width: w, height: h, pixels: px };
        super::draw_overlay(&mut img, 754.56, 3723.5, "2026-12-08 婚礼跟拍_A机位_4K60.mp4", &[120.0, 754.56, 1800.0, 3000.0]);
        image::save_buffer("/tmp/shot_preview.png", &img.pixels, w, h, image::ExtendedColorType::Rgba8).unwrap();
    }
}
