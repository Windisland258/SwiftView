//! 历史记录：最近打开的文件夹 / 文件，以及视频播放位置。
//!
//! 默认开启，设置 → 常规 可关闭；关闭时立即清空并不再记录。
//! 存在配置目录的 history.json，写盘在后台线程（只写最后一份）。

use crossbeam_channel::{Sender, unbounded};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 最近列表上限
const RECENT_MAX: usize = 24;
/// 记住播放位置的视频上限
const POS_MAX: usize = 200;
/// 离开头 / 结尾不到这么多秒就不记（从头播 / 已看完）
const EDGE: f64 = 10.0;

#[derive(Clone, Serialize, Deserialize)]
pub struct Recent {
    pub path: PathBuf,
    pub dir: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Data {
    /// 最近的在前
    #[serde(default)]
    recent: Vec<Recent>,
    /// (小写路径, 秒)，最近的在前
    #[serde(default)]
    positions: Vec<(String, f64)>,
}

pub struct History {
    data: Data,
    tx: Option<Sender<String>>,
    enabled: bool,
    /// 每次变化 +1（主页据此刷新“最近”）
    pub version: u64,
}

fn key(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

impl History {
    pub fn load(enabled: bool) -> Self {
        let path = crate::config::path().with_file_name("history.json");
        let data = if enabled { std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default() } else { Data::default() };
        let (tx, rx) = unbounded::<String>();
        std::thread::Builder::new()
            .name("history-save".into())
            .spawn(move || {
                while let Ok(mut s) = rx.recv() {
                    while let Ok(n) = rx.try_recv() {
                        s = n;
                    }
                    write(&path, &s);
                }
            })
            .ok();
        let mut h = Self { data, tx: Some(tx), enabled, version: 0 };
        if !enabled {
            // 关着的时候启动：把以前可能留下的文件也清掉
            h.save();
        }
        h
    }

    fn save(&mut self) {
        self.version += 1;
        let Some(tx) = &self.tx else { return };
        if !self.enabled && self.data.recent.is_empty() && self.data.positions.is_empty() {
            let _ = tx.send(String::new());
            return;
        }
        if let Ok(s) = serde_json::to_string(&self.data) {
            let _ = tx.send(s);
        }
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
        if !on {
            self.clear();
        }
    }

    pub fn clear(&mut self) {
        self.data = Data::default();
        self.save();
    }

    pub fn add(&mut self, path: &Path, dir: bool) {
        if !self.enabled || path.as_os_str().is_empty() {
            return;
        }
        let k = key(path);
        if self.data.recent.first().is_some_and(|r| key(&r.path) == k) {
            return;
        }
        self.data.recent.retain(|r| key(&r.path) != k);
        self.data.recent.insert(0, Recent { path: path.to_path_buf(), dir });
        self.data.recent.truncate(RECENT_MAX);
        self.save();
    }

    /// 还存在的最近文件夹 / 文件（各最多 n 个）
    pub fn recent(&self, n: usize) -> Vec<Recent> {
        let pick = |dir: bool| self.data.recent.iter().filter(move |r| r.dir == dir && if dir { r.path.is_dir() } else { r.path.is_file() }).take(n).cloned();
        pick(true).chain(pick(false)).collect()
    }

    pub fn count(&self) -> usize {
        self.data.recent.len() + self.data.positions.len()
    }

    pub fn position(&self, path: &Path) -> Option<f64> {
        if !self.enabled {
            return None;
        }
        let k = key(path);
        self.data.positions.iter().find(|(p, _)| *p == k).map(|(_, t)| *t)
    }

    /// 停止播放时调用：看了一部分就记住，没开始 / 快看完就忘掉
    pub fn set_position(&mut self, path: &Path, pos: f64, duration: f64) {
        if !self.enabled || duration <= 0.0 {
            return;
        }
        let k = key(path);
        let keep = pos > EDGE && pos < duration - EDGE;
        let had = self.data.positions.iter().any(|(p, _)| *p == k);
        if !keep && !had {
            return;
        }
        self.data.positions.retain(|(p, _)| *p != k);
        if keep {
            self.data.positions.insert(0, (k, pos));
            self.data.positions.truncate(POS_MAX);
        }
        self.save();
    }

    /// 文件改名 / 移动后跟着改
    pub fn rename(&mut self, from: &Path, to: &Path) {
        let (kf, kt) = (key(from), key(to));
        let mut hit = false;
        for r in &mut self.data.recent {
            if key(&r.path) == kf {
                r.path = to.to_path_buf();
                hit = true;
            }
        }
        for (p, _) in &mut self.data.positions {
            if *p == kf {
                *p = kt.clone();
                hit = true;
            }
        }
        if hit {
            self.save();
        }
    }
}

fn write(path: &PathBuf, s: &str) {
    if s.is_empty() {
        if path.exists() {
            let _ = std::fs::remove_file(path);
        }
        return;
    }
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = path.with_extension("json.tmp");
    if let Err(e) = std::fs::write(&tmp, s).and_then(|_| std::fs::rename(&tmp, path)) {
        log::warn!("保存历史记录失败：{e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk() -> History {
        History { data: Data::default(), tx: None, enabled: true, version: 0 }
    }

    #[test]
    fn recent_dedupe_and_positions() {
        let mut h = mk();
        h.add(Path::new("C:/a"), true);
        h.add(Path::new("C:/b.jpg"), false);
        h.add(Path::new("c:/A"), true);
        assert_eq!(h.data.recent.len(), 2);
        assert_eq!(h.data.recent[0].path, Path::new("c:/A"));
        h.set_position(Path::new("C:/v.mp4"), 5.0, 100.0);
        assert_eq!(h.position(Path::new("C:/v.mp4")), None);
        h.set_position(Path::new("C:/v.mp4"), 42.0, 100.0);
        assert_eq!(h.position(Path::new("c:/V.MP4")), Some(42.0));
        h.set_position(Path::new("C:/v.mp4"), 95.0, 100.0);
        assert_eq!(h.position(Path::new("C:/v.mp4")), None);
        h.set_enabled(false);
        h.add(Path::new("C:/x"), true);
        assert_eq!(h.count(), 0);
    }
}
