//! 文件操作：静默进回收站 / 移动 / 复制，以及统一的撤销栈。
//! 操作在后台线程执行，UI 先乐观更新；失败时回传错误由 UI 回滚。

use crate::scan::FileEntry;
use crate::util::Waker;
use crossbeam_channel::{Receiver, Sender, unbounded};
use std::path::{Path, PathBuf};

const UNDO_LIMIT: usize = 64;

#[derive(Clone, Debug)]
pub enum Action {
    Trashed { entry: FileEntry, index: usize },
    Moved { entry: FileEntry, index: usize, to: PathBuf },
    /// 在后台复制
    CopyFile { from: PathBuf, to: PathBuf },
    Renamed { from: PathBuf, to: PathBuf },
    /// 多选批量操作：一次撤销整组
    Group(Vec<Action>),
}

enum Job {
    Do(Action),
    Undo(Action),
}

pub enum Outcome {
    Done,
    Failed { action: Action, undo: bool, error: String },
    Undone,
}

pub struct Ops {
    tx: Sender<Job>,
    pub rx: Receiver<Outcome>,
    pub undo: Vec<Action>,
}

impl Ops {
    pub fn new(waker: Waker) -> Self {
        let (tx, jobs) = unbounded::<Job>();
        let (otx, rx) = unbounded();
        std::thread::Builder::new()
            .name("file-ops".into())
            .spawn(move || {
                for job in jobs {
                    let out = match job {
                        Job::Do(Action::Group(v)) => {
                            // 整组执行：失败的那几项回传给 UI 回滚
                            let (failed, err) = perform_group(&v);
                            match err {
                                None => Outcome::Done,
                                Some(e) => Outcome::Failed { action: Action::Group(failed), undo: false, error: e },
                            }
                        }
                        Job::Undo(Action::Group(v)) => {
                            let mut err = None;
                            let trashed: Vec<&Path> = v.iter().filter_map(|a| if let Action::Trashed { entry, .. } = a { Some(entry.path.as_path()) } else { None }).collect();
                            if !trashed.is_empty()
                                && let Err(e) = restore_many(&trashed)
                            {
                                err = Some(e);
                            }
                            for a in v.iter().filter(|a| !matches!(a, Action::Trashed { .. })) {
                                if let Err(e) = revert(a) {
                                    err.get_or_insert(e);
                                }
                            }
                            match err {
                                None => Outcome::Undone,
                                Some(e) => Outcome::Failed { action: Action::Group(v), undo: true, error: e },
                            }
                        }
                        Job::Do(a) => match perform(&a) {
                            Ok(()) => Outcome::Done,
                            Err(e) => Outcome::Failed { action: a, undo: false, error: e },
                        },
                        Job::Undo(a) => match revert(&a) {
                            Ok(()) => Outcome::Undone,
                            Err(e) => Outcome::Failed { action: a, undo: true, error: e },
                        },
                    };
                    let _ = otx.send(out);
                    waker.wake();
                }
            })
            .expect("spawn ops thread");
        Self { tx, rx, undo: Vec::new() }
    }

    pub fn submit(&mut self, a: Action) {
        self.undo.push(a.clone());
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        let _ = self.tx.send(Job::Do(a));
    }

    /// 弹出最近一次操作并在后台撤销；返回它以便 UI 立即恢复显示。
    pub fn undo_last(&mut self) -> Option<Action> {
        let a = self.undo.pop()?;
        let _ = self.tx.send(Job::Undo(a.clone()));
        Some(a)
    }

    /// 某操作执行失败：把它从撤销栈里去掉
    pub fn forget(&mut self, a: &Action) {
        if let Action::Group(failed) = a {
            // 整组里只有部分失败：从最近那组里去掉失败的项
            if let Some(i) = self.undo.iter().rposition(|x| matches!(x, Action::Group(v) if v.iter().any(|y| failed.iter().any(|f| same(f, y)))))
                && let Action::Group(v) = &mut self.undo[i]
            {
                {
                    v.retain(|y| !failed.iter().any(|f| same(f, y)));
                    if v.is_empty() {
                        self.undo.remove(i);
                    }
                }
            }
            return;
        }
        if let Some(i) = self.undo.iter().rposition(|x| same(x, a)) {
            self.undo.remove(i);
        }
    }
}

fn same(a: &Action, b: &Action) -> bool {
    match (a, b) {
        (Action::Trashed { entry: x, .. }, Action::Trashed { entry: y, .. }) => x.path == y.path,
        (Action::Moved { to: x, .. }, Action::Moved { to: y, .. }) => x == y,
        (Action::CopyFile { to: x, .. }, Action::CopyFile { to: y, .. }) => x == y,
        (Action::Renamed { to: x, .. }, Action::Renamed { to: y, .. }) => x == y,
        (Action::Group(x), Action::Group(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b)),
        _ => false,
    }
}

/// 目标目录里不重名的文件名：a.jpg → a (1).jpg …
pub fn unique_dest(dir: &Path, name: &std::ffi::OsStr) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let p = Path::new(name);
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    for i in 1.. {
        let c = dir.join(format!("{stem} ({i}){ext}"));
        if !c.exists() {
            return c;
        }
    }
    unreachable!()
}

/// 返回 (失败的项, 第一条错误)
fn perform_group(v: &[Action]) -> (Vec<Action>, Option<String>) {
    let mut failed = Vec::new();
    let mut err = None;
    let trashed: Vec<&Action> = v.iter().filter(|a| matches!(a, Action::Trashed { .. })).collect();
    if !trashed.is_empty() {
        let paths: Vec<&Path> = trashed.iter().filter_map(|a| if let Action::Trashed { entry, .. } = a { Some(entry.path.as_path()) } else { None }).collect();
        // 一次交给系统，比逐个进回收站快得多
        if let Err(e) = trash::delete_all(&paths) {
            err = Some(crate::tf!("移入回收站失败：{0}", e));
            failed.extend(trashed.iter().filter(|a| matches!(a, Action::Trashed { entry, .. } if entry.path.exists())).map(|a| (*a).clone()));
        }
    }
    for a in v.iter().filter(|a| !matches!(a, Action::Trashed { .. })) {
        if let Err(e) = perform(a) {
            err.get_or_insert(e);
            failed.push(a.clone());
        }
    }
    (failed, err)
}

fn perform(a: &Action) -> Result<(), String> {
    match a {
        Action::Trashed { entry, .. } => trash::delete(&entry.path).map_err(|e| crate::tf!("移入回收站失败：{0}", e)),
        Action::Moved { entry, to, .. } => move_file(&entry.path, to),
        Action::CopyFile { from, to } => copy_file(from, to),
        Action::Renamed { .. } => Ok(()), // 已在 UI 线程同步完成
        Action::Group(v) => perform_group(v).1.map_or(Ok(()), Err),
    }
}

fn revert(a: &Action) -> Result<(), String> {
    match a {
        Action::Trashed { entry, .. } => restore_from_trash(&entry.path),
        Action::Moved { entry, to, .. } => move_file(to, &entry.path),
        Action::CopyFile { to, .. } => std::fs::remove_file(to).map_err(|e| crate::tf!("删除副本失败：{0}", e)),
        Action::Renamed { from, to } => {
            if from.exists() {
                return Err(crate::tf!("无法撤销重命名：{0} 已存在", from.display()));
            }
            std::fs::rename(to, from).map_err(|e| crate::tf!("撤销重命名失败：{0}", e))
        }
        Action::Group(v) => v.iter().map(revert).find_map(Result::err).map_or(Ok(()), Err),
    }
}

pub fn copy_file(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::copy(from, to).map(|_| ()).map_err(|e| crate::tf!("复制失败：{0}", e))
}

fn move_file(from: &Path, to: &Path) -> Result<(), String> {
    if to.exists() {
        return Err(crate::tf!("目标已存在：{0}", to.display()));
    }
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(_) => {
            // 跨盘：复制后删除源文件
            std::fs::copy(from, to).map_err(|e| crate::tf!("移动失败：{0}", e))?;
            std::fs::remove_file(from).map_err(|e| {
                let _ = std::fs::remove_file(to);
                crate::tf!("移动失败：{0}", e)
            })
        }
    }
}

#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
fn restore_from_trash(orig: &Path) -> Result<(), String> {
    let items = trash::os_limited::list().map_err(|e| crate::tf!("读取回收站失败：{0}", e))?;
    let item = items
        .into_iter()
        .filter(|i| i.original_path() == orig)
        .max_by_key(|i| i.time_deleted)
        .ok_or_else(|| crate::i18n::tr("回收站里找不到这个文件").to_string())?;
    trash::os_limited::restore_all([item]).map_err(|e| crate::tf!("从回收站恢复失败：{0}", e))
}

/// 一次列出回收站，恢复一组文件
#[cfg(any(windows, all(unix, not(target_os = "macos"))))]
fn restore_many(origs: &[&Path]) -> Result<(), String> {
    let items = trash::os_limited::list().map_err(|e| crate::tf!("读取回收站失败：{0}", e))?;
    let mut pick = Vec::new();
    let mut missing = 0;
    for o in origs {
        match items.iter().filter(|i| i.original_path() == *o).max_by_key(|i| i.time_deleted) {
            Some(i) => pick.push(i.clone()),
            None => missing += 1,
        }
    }
    if !pick.is_empty() {
        trash::os_limited::restore_all(pick).map_err(|e| crate::tf!("从回收站恢复失败：{0}", e))?;
    }
    if missing > 0 {
        return Err(crate::tf!("回收站里找不到 {0} 个文件", missing));
    }
    Ok(())
}

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
fn restore_many(_origs: &[&Path]) -> Result<(), String> {
    Err(crate::i18n::tr("当前平台不支持从回收站恢复").into())
}

#[cfg(not(any(windows, all(unix, not(target_os = "macos")))))]
fn restore_from_trash(_orig: &Path) -> Result<(), String> {
    Err(crate::i18n::tr("当前平台不支持从回收站恢复").into())
}
