//! 持久化存储：
//! - 缩略图缓存：redb 单文件数据库（%LOCALAPPDATA%\SwiftView\thumbs.redb，便携模式放 exe 旁）。
//!   键 = 小写路径 | 修改时间 | 大小，文件一改就自动失效；值 = 8 字节写入时间 + JPEG。
//!   超出上限时按写入时间淘汰最旧的。另一个 SwiftView 实例占用数据库时，本实例只用内存。
//! - 文件夹排序记忆：一个小 JSON（与配置同目录），多实例互不锁。

use crate::scan::{SortKey, SortSpec};
use parking_lot::Mutex;
use redb::{Database, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const THUMBS: TableDefinition<&str, &[u8]> = TableDefinition::new("thumbs_v1");

pub struct ThumbStore {
    db: Mutex<Option<Database>>,
    path: Mutex<PathBuf>,
}

/// 默认缓存目录（设置里没指定位置时）
pub fn default_cache_dir() -> PathBuf {
    let cfg = crate::config::path();
    if cfg.file_name().is_some_and(|n| n == "SwiftView.toml") {
        // 便携模式
        return cfg.parent().map(Path::to_path_buf).unwrap_or_default();
    }
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).map(|p| p.join("SwiftView"))
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
            .map(|p| p.join("swiftview"))
    };
    base.unwrap_or_else(|| std::env::temp_dir().join("SwiftView"))
}

fn open_db(path: &Path) -> Option<Database> {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    match Database::create(path) {
        Ok(db) => Some(db),
        Err(redb::DatabaseError::DatabaseAlreadyOpen) => {
            log::info!("缩略图缓存被另一个实例占用，本实例仅使用内存");
            None
        }
        Err(e) => {
            log::warn!("缩略图缓存损坏（{e}），重建");
            let _ = std::fs::remove_file(path);
            Database::create(path).map_err(|e| log::warn!("缩略图缓存不可用：{e}")).ok()
        }
    }
}

pub fn thumb_key(path: &Path, modified: u64, size: u64) -> String {
    format!("{}|{modified}|{size}", path.to_string_lossy().to_lowercase())
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl ThumbStore {
    /// `custom`：设置里指定的缓存目录（空 = 默认）
    pub fn open(custom: &str) -> Self {
        let dir = if custom.trim().is_empty() { default_cache_dir() } else { PathBuf::from(custom.trim()) };
        let path = dir.join("thumbs.redb");
        let db = open_db(&path);
        Self { db: Mutex::new(db), path: Mutex::new(path) }
    }

    pub fn dir(&self) -> PathBuf {
        self.path.lock().parent().map(Path::to_path_buf).unwrap_or_default()
    }

    /// 把缓存数据库搬到新目录（同盘重命名，跨盘复制后删除旧文件），然后在新位置重新打开
    pub fn relocate(&self, new_dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(new_dir).map_err(|e| format!("无法创建目录：{e}"))?;
        let new_path = new_dir.join("thumbs.redb");
        let mut db = self.db.lock();
        let mut path = self.path.lock();
        if *path == new_path {
            return Ok(());
        }
        *db = None; // 关闭数据库，释放文件
        let mut moved = Ok(());
        if path.exists() && !new_path.exists() {
            moved = std::fs::rename(&*path, &new_path).or_else(|_| {
                std::fs::copy(&*path, &new_path).map(|_| {
                    let _ = std::fs::remove_file(&*path);
                })
            });
        }
        *db = open_db(&new_path);
        *path = new_path;
        match (moved, db.is_some()) {
            (Ok(()), true) => Ok(()),
            (Err(e), true) => Err(format!("旧缓存没能搬过去（{e}），新位置从空开始")),
            (_, false) => Err("新位置无法写入缓存".into()),
        }
    }


    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        let g = self.db.lock();
        let db = g.as_ref()?;
        let txn = db.begin_read().ok()?;
        let t = txn.open_table(THUMBS).ok()?;
        let v = t.get(key).ok()??;
        let b = v.value();
        (b.len() > 8).then(|| b[8..].to_vec())
    }

    /// 批量写入（由缩略图 worker 攒批后调用）
    pub fn put_many(&self, items: &[(String, Vec<u8>)]) {
        if items.is_empty() {
            return;
        }
        let g = self.db.lock();
        let Some(db) = g.as_ref() else { return };
        let res = (|| -> Result<(), redb::Error> {
            let txn = db.begin_write()?;
            {
                let mut t = txn.open_table(THUMBS)?;
                let stamp = now_secs().to_le_bytes();
                let mut buf = Vec::new();
                for (k, v) in items {
                    buf.clear();
                    buf.extend_from_slice(&stamp);
                    buf.extend_from_slice(v);
                    t.insert(k.as_str(), buf.as_slice())?;
                }
            }
            txn.commit()?;
            Ok(())
        })();
        if let Err(e) = res {
            log::warn!("写缩略图缓存失败：{e}");
        }
    }

    pub fn file_size(&self) -> u64 {
        std::fs::metadata(&*self.path.lock()).map_or(0, |m| m.len())
    }

    pub fn available(&self) -> bool {
        self.db.lock().is_some()
    }

    /// 超出上限时淘汰最旧的条目，直到降到上限的 80%
    pub fn prune(&self, budget: u64) {
        let mut g = self.db.lock();
        let Some(db) = g.as_mut() else { return };
        let res = (|| -> Result<bool, redb::Error> {
            let mut items: Vec<(u64, String, u64)> = Vec::new();
            let mut total = 0u64;
            {
                let txn = db.begin_read()?;
                let t = match txn.open_table(THUMBS) {
                    Ok(t) => t,
                    Err(redb::TableError::TableDoesNotExist(_)) => return Ok(false),
                    Err(e) => return Err(e.into()),
                };
                for r in t.iter()? {
                    let (k, v) = r?;
                    let b = v.value();
                    let stamp = b.get(..8).map_or(0, |s| u64::from_le_bytes(s.try_into().unwrap()));
                    let len = (k.value().len() + b.len()) as u64;
                    total += len;
                    items.push((stamp, k.value().to_string(), len));
                }
            }
            if total <= budget {
                return Ok(false);
            }
            items.sort_unstable_by_key(|x| x.0);
            let target = budget * 8 / 10;
            let txn = db.begin_write()?;
            {
                let mut t = txn.open_table(THUMBS)?;
                for (_, k, len) in items {
                    if total <= target {
                        break;
                    }
                    t.remove(k.as_str())?;
                    total -= len;
                }
            }
            txn.commit()?;
            Ok(true)
        })();
        match res {
            Ok(true) => {
                let _ = db.compact(redb::CompactionMode::default());
                log::info!("缩略图缓存已淘汰到 {} MB 以内", budget / 1_048_576);
            }
            Ok(false) => {}
            Err(e) => log::warn!("淘汰缩略图缓存失败：{e}"),
        }
    }

    pub fn clear(&self) {
        let mut g = self.db.lock();
        let Some(db) = g.as_mut() else { return };
        let res = (|| -> Result<(), redb::Error> {
            let txn = db.begin_write()?;
            txn.delete_table(THUMBS)?;
            txn.commit()?;
            Ok(())
        })();
        if let Err(e) = res {
            log::warn!("清空缩略图缓存失败：{e}");
        }
        let _ = db.compact(redb::CompactionMode::default());
    }

    #[allow(dead_code)]
    pub fn len(&self) -> u64 {
        let g = self.db.lock();
        let Some(db) = g.as_ref() else { return 0 };
        db.begin_read().ok().and_then(|t| t.open_table(THUMBS).ok()).and_then(|t| t.len().ok()).unwrap_or(0)
    }
}

// ───────────────────────── 文件夹排序记忆 ─────────────────────────

pub struct FolderSorts {
    map: HashMap<String, (u8, bool)>,
    path: PathBuf,
}

fn key_code(k: SortKey) -> u8 {
    match k {
        SortKey::Name => 0,
        SortKey::Modified => 1,
        SortKey::Created => 2,
        SortKey::Size => 3,
    }
}

fn code_key(c: u8) -> SortKey {
    match c {
        0 => SortKey::Name,
        2 => SortKey::Created,
        3 => SortKey::Size,
        _ => SortKey::Modified,
    }
}

fn dir_key(dir: &Path) -> String {
    dir.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase()
}

impl FolderSorts {
    pub fn load() -> Self {
        let path = crate::config::path().with_file_name("folder-sort.json");
        let map = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        Self { map, path }
    }

    pub fn get(&self, dir: &Path) -> SortSpec {
        self.map
            .get(&dir_key(dir))
            .map_or_else(SortSpec::default, |&(k, asc)| SortSpec { key: code_key(k), ascending: asc })
    }

    pub fn set(&mut self, dir: &Path, spec: SortSpec) {
        if spec == SortSpec::default() {
            self.map.remove(&dir_key(dir));
        } else {
            self.map.insert(dir_key(dir), (key_code(spec.key), spec.ascending));
        }
        self.save();
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.save();
    }

    fn save(&self) {
        if let Some(d) = self.path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(s) = serde_json::to_string(&self.map)
            && let Err(e) = std::fs::write(&self.path, s)
        {
            log::warn!("保存排序记忆失败：{e}");
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn relocate_moves_db() {
        let base = std::env::temp_dir().join(format!("sv-reloc-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        let s = super::ThumbStore::open(&a.display().to_string());
        s.put_many(&[("k".into(), vec![1, 2, 3])]);
        s.relocate(&b).unwrap();
        assert!(!a.join("thumbs.redb").exists());
        assert_eq!(s.get("k"), Some(vec![1, 2, 3]));
        assert_eq!(s.dir(), b);
        let _ = std::fs::remove_dir_all(&base);
    }
}
