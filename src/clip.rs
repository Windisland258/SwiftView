//! 入出点快剪：调用 ffmpeg 无损复制（-c copy），输出到视频旁的 _clips 文件夹。

use std::path::{Path, PathBuf};
use std::process::Command;

const EXE: &str = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };

fn in_dir(d: &Path) -> Option<PathBuf> {
    [d.join("bin").join(EXE), d.join(EXE)].into_iter().find(|p| p.is_file())
}

/// 查找顺序：设置里指定的 → 程序同目录 → PATH → 各盘根目录的 FFmpeg 文件夹。
/// 结果缓存几秒（设置页每帧都会问）
pub fn find_ffmpeg(configured: &str) -> Option<PathBuf> {
    use parking_lot::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(String, Option<PathBuf>, Instant)>> = Mutex::new(None);
    if let Some((k, v, at)) = &*CACHE.lock()
        && k == configured
        && at.elapsed() < Duration::from_secs(3)
    {
        return v.clone();
    }
    let v = find_uncached(configured);
    *CACHE.lock() = Some((configured.to_string(), v.clone(), Instant::now()));
    v
}

fn find_uncached(configured: &str) -> Option<PathBuf> {
    let c = configured.trim().trim_matches('"');
    if !c.is_empty() {
        let p = PathBuf::from(c);
        if p.is_file() {
            return Some(p);
        }
        if let Some(c) = in_dir(&p) {
            return Some(c);
        }
    }
    if let Some(d) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        for cand in [d.join(EXE), d.join("ffmpeg").join("bin").join(EXE)] {
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    if let Some(p) = std::env::var_os("PATH").and_then(|paths| std::env::split_paths(&paths).map(|d| d.join(EXE)).find(|p| p.is_file())) {
        return Some(p);
    }
    // 常见的手动解压位置：各盘根目录下的 FFmpeg / ffmpeg 文件夹（含 bin 子文件夹）
    if cfg!(windows) {
        for drive in b'C'..=b'Z' {
            let root = PathBuf::from(format!("{}:\\", drive as char));
            for dir in ["FFmpeg", "ffmpeg", "Program Files\\ffmpeg", "Tools\\ffmpeg"] {
                let d = root.join(dir);
                if !d.is_dir() {
                    continue;
                }
                if let Some(p) = in_dir(&d) {
                    return Some(p);
                }
                // 解压后常多一层版本号文件夹：FFmpeg\ffmpeg-7.1-essentials_build\bin\ffmpeg.exe
                if let Ok(rd) = std::fs::read_dir(&d) {
                    for e in rd.flatten().filter(|e| e.path().is_dir()) {
                        if let Some(p) = in_dir(&e.path()) {
                            return Some(p);
                        }
                    }
                }
            }
        }
    }
    None
}

fn out_path(src: &Path, a: f64, b: f64) -> PathBuf {
    let dir = src.parent().map(Path::to_path_buf).unwrap_or_default().join("_clips");
    let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "clip".into());
    let ext = src.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_else(|| "mp4".into());
    let base = format!("{stem}_{}-{}", crate::shot::stamp(a), crate::shot::stamp(b));
    let mut out = dir.join(format!("{base}.{ext}"));
    let mut n = 2;
    while out.exists() {
        out = dir.join(format!("{base}_{n}.{ext}"));
        n += 1;
    }
    out
}

fn run(ffmpeg: &Path, args: &[String]) -> Result<(), String> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW：不弹黑窗
    }
    let out = cmd.output().map_err(|e| crate::tf!("无法启动 ffmpeg：{0}", e))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let tail: Vec<&str> = err.lines().rev().filter(|l| !l.trim().is_empty()).take(3).collect();
    Err(tail.into_iter().rev().collect::<Vec<_>>().join(" / "))
}

/// 后台线程里调用。返回输出文件路径
pub fn export(ffmpeg: &Path, src: &Path, a: f64, b: f64) -> Result<PathBuf, String> {
    let out = out_path(src, a, b);
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d).map_err(|e| crate::tf!("无法创建 _clips 文件夹：{0}", e))?;
    }
    let base = |maps: &[&str]| -> Vec<String> {
        let mut v: Vec<String> = ["-hide_banner", "-nostdin", "-y", "-ss"].iter().map(|s| s.to_string()).collect();
        v.push(format!("{a:.3}"));
        v.push("-i".into());
        v.push(src.display().to_string());
        v.push("-t".into());
        v.push(format!("{:.3}", b - a));
        v.extend(maps.iter().map(|s| s.to_string()));
        v.extend(["-c", "copy", "-avoid_negative_ts", "make_zero"].iter().map(|s| s.to_string()));
        v.push(out.display().to_string());
        v
    };
    let t0 = std::time::Instant::now();
    // 先保留全部音视频与字幕轨；容器不接受某些轨道时退回只要画面 + 声音
    let r = run(ffmpeg, &base(&["-map", "0", "-dn", "-ignore_unknown"])).or_else(|e1| {
        log::warn!("ffmpeg 全轨道导出失败，改为只导出音视频：{e1}");
        run(ffmpeg, &base(&["-map", "0:v:0", "-map", "0:a?"]))
    });
    match r {
        Ok(()) => {
            log::info!("ffmpeg 导出 {:.1}s 片段用时 {:.0} ms", b - a, t0.elapsed().as_secs_f64() * 1000.0);
            Ok(out)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&out);
            Err(crate::tf!("导出失败：{0}", e))
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn out_name() {
        let p = super::out_path(std::path::Path::new("/nonexistent/v/a.mov"), 1.5, 62.25);
        assert_eq!(p, std::path::PathBuf::from("/nonexistent/v/_clips/a_00h00m01s500ms-00h01m02s250ms.mov"));
    }
}
