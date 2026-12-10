use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// 后台线程唤醒 UI 事件循环用的句柄（合并多次唤醒，避免事件风暴）。
#[derive(Clone)]
pub struct Waker {
    pending: Arc<AtomicBool>,
    f: Arc<dyn Fn() + Send + Sync>,
}

impl Waker {
    pub fn new(f: impl Fn() + Send + Sync + 'static) -> Self {
        Self { pending: Arc::new(AtomicBool::new(false)), f: Arc::new(f) }
    }
    pub fn wake(&self) {
        if !self.pending.swap(true, Ordering::AcqRel) {
            (self.f)();
        }
    }
    /// UI 线程处理完唤醒后调用。
    pub fn clear(&self) {
        self.pending.store(false, Ordering::Release);
    }
}

pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 { format!("{bytes} B") } else if v >= 100.0 { format!("{v:.0} {}", UNITS[u]) } else { format!("{v:.1} {}", UNITS[u]) }
}

/// FileEntry 时间戳（Windows FILETIME / 其他平台为 1970 起的 100ns 计数）→ 本地时间文本
pub fn format_filetime(ticks: u64) -> String {
    #[cfg(windows)]
    let unix_100ns = ticks.saturating_sub(116_444_736_000_000_000);
    #[cfg(not(windows))]
    let unix_100ns = ticks;
    let secs = (unix_100ns / 10_000_000) as i64;
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}
