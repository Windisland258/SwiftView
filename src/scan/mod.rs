//! 文件夹极速枚举 + 毫秒级排序。
//!
//! - Windows：`FindFirstFileExW(FindExInfoBasic, FIND_FIRST_EX_LARGE_FETCH)`，
//!   只取文件名 / 大小 / 创建时间 / 修改时间，绝不打开文件。
//! - 其他平台：`std::fs::read_dir` 兜底（仅用于开发期在 Linux 上跑单元测试）。
//!
//! 所有 I/O 都在独立线程完成，结果通过 channel 回传并唤醒 UI。

mod natural;
#[cfg(windows)]
mod win32;

pub use natural::natural_cmp;

use crate::util::Waker;
use crossbeam_channel::{Receiver, unbounded};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// 支持的图片扩展名（小写）。
pub const IMAGE_EXTS: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "apng", "webp", "gif", "bmp", "dib", "tif", "tiff", "ico",
    "avif", "heic", "heif",
];

#[cfg_attr(windows, allow(dead_code))]
pub fn is_image_path(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(is_listed_ext)
}

pub fn is_image_ext(ext: &str) -> bool {
    IMAGE_EXTS.iter().any(|e| e.eq_ignore_ascii_case(ext))
}

/// 浏览 / 看图列表里出现的文件：图片 + 视频
pub fn is_listed_ext(ext: &str) -> bool {
    is_image_ext(ext) || crate::video::is_video_ext(ext)
}

/// 目录中的一个图片文件。时间统一为 Windows FILETIME 语义（100ns 计数），只用于比较。
#[derive(Clone, Debug)]
pub struct FileEntry {
    pub path: PathBuf,
    pub name: Box<str>,
    pub size: u64,
    pub created: u64,
    pub modified: u64,
}

/// 子文件夹（浏览模式显示在网格最前面，始终按名称自然排序）
#[derive(Clone, Debug)]
pub struct DirEntry {
    pub path: PathBuf,
    pub name: Box<str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Modified,
    Created,
    Size,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SortSpec {
    pub key: SortKey,
    pub ascending: bool,
}

impl Default for SortSpec {
    /// 全局默认：修改时间倒序（需求 5.1）。
    fn default() -> Self {
        Self { key: SortKey::Modified, ascending: false }
    }
}

pub fn sort_entries(entries: &mut [FileEntry], spec: SortSpec) {
    let cmp = |a: &FileEntry, b: &FileEntry| -> Ordering {
        let primary = match spec.key {
            SortKey::Name => natural_cmp(&a.name, &b.name),
            SortKey::Modified => a.modified.cmp(&b.modified),
            SortKey::Created => a.created.cmp(&b.created),
            SortKey::Size => a.size.cmp(&b.size),
        };
        let primary = if spec.ascending { primary } else { primary.reverse() };
        // 次级键永远按文件名正序，保证排序稳定可预期
        primary.then_with(|| natural_cmp(&a.name, &b.name))
    };
    entries.sort_unstable_by(cmp);
}

pub struct ScanResult {
    pub dir: PathBuf,
    pub entries: Vec<FileEntry>,
    pub dirs: Vec<DirEntry>,
    pub enum_time: Duration,
    pub sort_time: Duration,
    pub error: Option<String>,
}

/// 同步枚举（在调用线程执行）：图片文件 + 子文件夹（跳过隐藏 / 系统文件夹）。
pub fn enumerate_dir(dir: &Path) -> std::io::Result<(Vec<FileEntry>, Vec<DirEntry>)> {
    #[cfg(windows)]
    {
        win32::enumerate(dir)
    }
    #[cfg(not(windows))]
    {
        enumerate_std(dir)
    }
}

#[cfg(not(windows))]
fn enumerate_std(dir: &Path) -> std::io::Result<(Vec<FileEntry>, Vec<DirEntry>)> {
    use std::time::UNIX_EPOCH;
    let to_ticks = |t: std::io::Result<std::time::SystemTime>| -> u64 {
        t.ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| (d.as_nanos() / 100) as u64)
            .unwrap_or(0)
    };
    let mut out = Vec::with_capacity(1024);
    let mut dirs = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let Ok(e) = e else { continue };
        let Ok(md) = e.metadata() else { continue };
        if md.is_dir() {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.starts_with('.') {
                dirs.push(DirEntry { path: e.path(), name: name.into() });
            }
            continue;
        }
        if !md.is_file() {
            continue;
        }
        let path = e.path();
        if !is_image_path(&path) {
            continue;
        }
        out.push(FileEntry {
            name: e.file_name().to_string_lossy().into(),
            path,
            size: md.len(),
            created: to_ticks(md.created()),
            modified: to_ticks(md.modified()),
        });
    }
    Ok((out, dirs))
}

/// 在后台线程枚举 + 排序，完成后唤醒 UI。
/// `yield_to`：机械硬盘上先等它（当前图读完盘）再枚举，上万文件的文件夹会和首图抢磁头。
pub fn spawn_scan(dir: PathBuf, spec: SortSpec, waker: Waker, yield_to: Option<impl FnOnce(Duration) + Send + 'static>) -> Receiver<ScanResult> {
    let (tx, rx) = unbounded();
    std::thread::Builder::new()
        .name("dir-scan".into())
        .spawn(move || {
            if let Some(wait) = yield_to
                && crate::drive::is_slow(&dir)
            {
                wait(Duration::from_millis(2500));
            }
            let t0 = Instant::now();
            let (mut entries, mut dirs, error) = match enumerate_dir(&dir) {
                Ok((f, d)) => (f, d, None),
                Err(e) => (Vec::new(), Vec::new(), Some(e.to_string())),
            };
            dirs.sort_unstable_by(|a, b| natural_cmp(&a.name, &b.name));
            let enum_time = t0.elapsed();
            let t1 = Instant::now();
            sort_entries(&mut entries, spec);
            let sort_time = t1.elapsed();
            log::info!(
                "scan {}: {} files, enum {:?}, sort {:?}",
                dir.display(),
                entries.len(),
                enum_time,
                sort_time
            );
            let _ = tx.send(ScanResult { dir, entries, dirs, enum_time, sort_time, error });
            waker.wake();
        })
        .expect("spawn scan thread");
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fe(name: &str, size: u64, m: u64) -> FileEntry {
        FileEntry { path: name.into(), name: name.into(), size, created: m, modified: m }
    }

    #[test]
    fn sort_modified_desc_then_name() {
        let mut v = vec![fe("b.jpg", 1, 5), fe("a.jpg", 1, 5), fe("c.jpg", 1, 9)];
        sort_entries(&mut v, SortSpec::default());
        let names: Vec<_> = v.iter().map(|e| &*e.name).collect();
        assert_eq!(names, ["c.jpg", "a.jpg", "b.jpg"]);
    }

    #[test]
    fn sort_10k_fast() {
        let mut v: Vec<_> = (0..10_000u64)
            .map(|i| fe(&format!("IMG_{:05}.jpg", (i * 7919) % 10_000), i, i * 31 % 977))
            .collect();
        let t = Instant::now();
        sort_entries(&mut v, SortSpec { key: SortKey::Name, ascending: true });
        let el = t.elapsed();
        assert_eq!(&*v[0].name, "IMG_00000.jpg");
        assert!(el.as_millis() < 100, "sort took {el:?}");
    }
}
