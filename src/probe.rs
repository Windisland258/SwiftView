//! 只读文件头拿到图片尺寸（机械硬盘上十几毫秒），供启动时决定窗口大小；不等整张图读完。
//! 磁盘访问全部在后台线程：机械硬盘休眠时，界面线程碰一下文件就要等它转起来（好几秒）。

use crate::util::Waker;
use crossbeam_channel::{Receiver, bounded};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub struct Probe {
    pub path: PathBuf,
    /// 显示尺寸（已按 EXIF 方向换算）；视频、HEIC 等读不出时为 None
    pub dims: Option<(u32, u32)>,
    pub is_dir: bool,
}

pub fn spawn(path: PathBuf, waker: Waker) -> Receiver<Probe> {
    let (tx, rx) = bounded(1);
    std::thread::Builder::new()
        .name("probe".into())
        .spawn(move || {
            let t = std::time::Instant::now();
            let is_dir = path.is_dir();
            let dims = if is_dir || crate::video::is_video_path(&path) { None } else { dimensions(&path) };
            log::info!("文件头：{dims:?}，{} ms", t.elapsed().as_millis());
            let _ = tx.send(Probe { path, dims, is_dir });
            waker.wake();
        })
        .ok();
    rx
}

pub fn dimensions(path: &Path) -> Option<(u32, u32)> {
    let mut f = File::open(path).ok()?;
    let mut head = Vec::with_capacity(64 * 1024);
    (&mut f).take(64 * 1024).read_to_end(&mut head).ok()?;
    if head.starts_with(&[0xFF, 0xD8]) {
        let (w, h) = jpeg_size(&mut f)?;
        let o = crate::decode::embedded::scan(&head).orientation;
        return Some(if o >= 5 { (h, w) } else { (w, h) });
    }
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        let n = |i: usize| head.get(i..i + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
        return valid(n(16)?, n(20)?);
    }
    f.seek(SeekFrom::Start(0)).ok()?;
    let (w, h) = image::ImageReader::new(BufReader::new(f)).with_guessed_format().ok()?.into_dimensions().ok()?;
    valid(w, h)
}

fn valid(w: u32, h: u32) -> Option<(u32, u32)> {
    (w > 0 && h > 0).then_some((w, h))
}

/// 逐段跳到 SOFn：ICC / EXIF 再大也只读段头，不把内容读进来
fn jpeg_size(f: &mut (impl Read + Seek)) -> Option<(u32, u32)> {
    f.seek(SeekFrom::Start(2)).ok()?;
    let mut r = BufReader::with_capacity(32 * 1024, f);
    let mut b = [0u8; 2];
    for _ in 0..4096 {
        r.read_exact(&mut b[..1]).ok()?;
        if b[0] != 0xFF {
            continue;
        }
        while b[0] == 0xFF {
            r.read_exact(&mut b[..1]).ok()?;
        }
        let marker = b[0];
        match marker {
            0x00 | 0x01 | 0xD0..=0xD8 => continue,
            0xD9 | 0xDA => return None,
            _ => {}
        }
        r.read_exact(&mut b).ok()?;
        let len = u16::from_be_bytes(b) as i64;
        if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            let mut s = [0u8; 5];
            r.read_exact(&mut s).ok()?;
            return valid(u16::from_be_bytes([s[3], s[4]]) as u32, u16::from_be_bytes([s[1], s[2]]) as u32);
        }
        r.seek_relative((len - 2).max(0)).ok()?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jpeg_size_skips_segments() {
        let mut d = vec![0xFF, 0xD8, 0xFF, 0xE2, 0xFF, 0xFF];
        d.extend(std::iter::repeat_n(0xAB, 65533)); // 一个占满的 ICC 段
        d.extend([0xFF, 0xC4, 0, 3, 0]); // DHT 不是 SOF
        d.extend([0xFF, 0xC2, 0, 11, 8, 0x0B, 0xB8, 0x0F, 0xA0, 3, 0]);
        assert_eq!(jpeg_size(&mut std::io::Cursor::new(d)), Some((4000, 3000)));
        assert_eq!(jpeg_size(&mut std::io::Cursor::new(vec![0xFF, 0xD8, 0xFF])), None);
    }

    #[test]
    fn matches_real_encoder() {
        let dir = std::env::temp_dir().join(format!("sv-probe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for ext in ["jpg", "png", "gif", "bmp", "webp", "tiff"] {
            let p = dir.join(format!("a.{ext}"));
            image::RgbImage::new(321, 123).save(&p).unwrap();
            assert_eq!(dimensions(&p), Some((321, 123)), "{ext}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
