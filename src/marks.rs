//! 本地标记：视频时间轴标记（以后的“精选”也放这里）。
//!
//! 存在配置目录的 marks.json，只记用户主动打的点，不记浏览历史。
//! 写盘在后台线程做：界面只把最新内容丢进通道，写线程只写最后一份。

use crossbeam_channel::{Sender, unbounded};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Default, Serialize, Deserialize)]
struct Data {
    /// 文件路径（小写）→ 标记时间（秒，升序）
    #[serde(default)]
    markers: BTreeMap<String, Vec<f64>>,
    /// 精选的文件（小写路径）
    #[serde(default)]
    picks: std::collections::BTreeSet<String>,
}

pub struct Marks {
    data: Data,
    tx: Sender<String>,
    /// 精选集合每次变化 +1（浏览页据此重建“仅精选”过滤）
    pub pick_gen: u64,
}

pub fn key(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

/// 两个标记靠得太近（同一帧附近）视为同一个
const SAME: f64 = 0.05;

impl Marks {
    pub fn load() -> Self {
        let path = crate::config::path().with_file_name("marks.json");
        let data = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let (tx, rx) = unbounded::<String>();
        std::thread::Builder::new()
            .name("marks-save".into())
            .spawn(move || {
                while let Ok(mut s) = rx.recv() {
                    while let Ok(n) = rx.try_recv() {
                        s = n;
                    }
                    write_atomic(&path, &s);
                }
            })
            .ok();
        Self { data, tx, pick_gen: 0 }
    }

    fn save(&self) {
        if let Ok(s) = serde_json::to_string(&self.data) {
            let _ = self.tx.send(s);
        }
    }

    pub fn markers(&self, p: &Path) -> &[f64] {
        self.data.markers.get(&key(p)).map_or(&[], Vec::as_slice)
    }

    /// 加一个标记；已有很近的标记时不重复加。返回 true 表示新加了
    pub fn add(&mut self, p: &Path, t: f64) -> bool {
        let t = (t * 1000.0).round() / 1000.0;
        let v = self.data.markers.entry(key(p)).or_default();
        if v.iter().any(|x| (x - t).abs() < SAME) {
            return false;
        }
        let i = v.partition_point(|x| *x < t);
        v.insert(i, t);
        self.save();
        true
    }

    /// 删掉离 t 最近、且在 within 秒以内的标记，返回删掉的时间
    pub fn remove_near(&mut self, p: &Path, t: f64, within: f64) -> Option<f64> {
        let k = key(p);
        let v = self.data.markers.get_mut(&k)?;
        let (i, d) = v.iter().enumerate().map(|(i, x)| (i, (x - t).abs())).min_by(|a, b| a.1.total_cmp(&b.1))?;
        if d > within {
            return None;
        }
        let x = v.remove(i);
        if v.is_empty() {
            self.data.markers.remove(&k);
        }
        self.save();
        Some(x)
    }

    /// 当前时间之前 / 之后最近的标记（跳过紧挨着当前位置的那个）
    pub fn neighbor(&self, p: &Path, t: f64, forward: bool) -> Option<f64> {
        let v = self.markers(p);
        if forward {
            v.iter().copied().find(|x| *x > t + 0.25)
        } else {
            v.iter().rev().copied().find(|x| *x < t - 0.25)
        }
    }

    pub fn rename(&mut self, from: &Path, to: &Path) {
        let mut changed = false;
        if let Some(v) = self.data.markers.remove(&key(from)) {
            self.data.markers.insert(key(to), v);
            changed = true;
        }
        if self.data.picks.remove(&key(from)) {
            self.data.picks.insert(key(to));
            self.pick_gen += 1;
            changed = true;
        }
        if changed {
            self.save();
        }
    }

    // ───────────── 精选 ─────────────

    pub fn is_picked(&self, p: &Path) -> bool {
        !self.data.picks.is_empty() && self.data.picks.contains(&key(p))
    }

    /// 一组文件：只要有一个没精选就全部精选，否则全部取消。返回操作后是否为精选
    pub fn toggle_picks(&mut self, ps: &[std::path::PathBuf]) -> bool {
        let on = ps.iter().any(|p| !self.is_picked(p));
        for p in ps {
            if on {
                self.data.picks.insert(key(p));
            } else {
                self.data.picks.remove(&key(p));
            }
        }
        self.pick_gen += 1;
        self.save();
        on
    }

    pub fn pick_count(&self) -> usize {
        self.data.picks.len()
    }

    pub fn clear_picks(&mut self) {
        self.data.picks.clear();
        self.pick_gen += 1;
        self.save();
    }

    pub fn video_count(&self) -> usize {
        self.data.markers.len()
    }

    pub fn clear_markers(&mut self) {
        self.data.markers.clear();
        self.save();
    }
}

fn write_atomic(path: &PathBuf, s: &str) {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = path.with_extension("json.tmp");
    let r = std::fs::write(&tmp, s).and_then(|_| std::fs::rename(&tmp, path));
    if let Err(e) = r {
        log::warn!("保存标记失败：{e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk() -> Marks {
        let (tx, _rx) = unbounded();
        Marks { data: Data::default(), tx, pick_gen: 0 }
    }

    #[test]
    fn add_remove_neighbor() {
        let mut m = mk();
        let p = Path::new("C:/V/a.mp4");
        assert!(m.add(p, 10.0));
        assert!(m.add(p, 2.0));
        assert!(!m.add(p, 10.01));
        assert_eq!(m.markers(Path::new("c:/v/A.MP4")), &[2.0, 10.0]);
        assert_eq!(m.neighbor(p, 2.0, true), Some(10.0));
        assert_eq!(m.neighbor(p, 10.0, false), Some(2.0));
        assert_eq!(m.neighbor(p, 10.0, true), None);
        assert_eq!(m.remove_near(p, 5.0, 2.0), None);
        assert_eq!(m.remove_near(p, 9.0, 2.0), Some(10.0));
    }
}
