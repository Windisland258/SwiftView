//! 后台解码线程池 + 字节预算 LRU 缓存 + Generation 取消。
//!
//! - `focus()` 每次调用 generation+1，清空旧队列：快速连切时过期任务直接丢弃，不会堆积。
//! - 当前图优先级最高（0），邻居按距离递增排队：+1, -1, +2, +3, -2, +4 …
//! - 缓存按字节计费（默认 4 GB），只淘汰不在当前"保护窗口"内的条目。

use crate::decode::{DecodedImage, decode_data, early_preview, quick_preview, read_file_with};
use crate::util::Waker;
use parking_lot::{Condvar, Mutex};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};


#[derive(Clone)]
pub enum Slot {
    Ready(Arc<DecodedImage>),
    /// 超大图的临时低清预览，完整解码完成后被 Ready 替换
    Preview(Arc<DecodedImage>),
    Failed(Arc<str>),
}

struct Job {
    path: PathBuf,
    generation: u64,
    priority: u32,
}

struct CacheEntry {
    slot: Slot,
    bytes: usize,
    last_used: u64,
}

#[derive(Default)]
struct Cache {
    map: HashMap<PathBuf, CacheEntry>,
    total: usize,
    clock: u64,
}

struct State {
    queue: Vec<Job>,
    inflight: HashSet<PathBuf>,
    protected: HashSet<PathBuf>,
    /// 当前图。它在读 / 解码时不启动预加载，避免与它争抢磁盘与内存带宽
    current: Option<PathBuf>,
    /// 正在读盘的文件
    reading: HashSet<PathBuf>,
    /// 当前文件夹在机械硬盘 / 网络上：预加载同一时刻只读一个，来回寻道反而更慢
    slow: bool,
    shutdown: bool,
}

struct Shared {
    state: Mutex<State>,
    cv: Condvar,
    cache: Mutex<Cache>,
    generation: AtomicU64,
    budget: std::sync::atomic::AtomicUsize,
    waker: Waker,
    color: Arc<crate::color::ColorCtx>,
}

pub struct Loader {
    shared: Arc<Shared>,
}

impl Loader {
    pub fn new(waker: Waker, budget: usize, color: Arc<crate::color::ColorCtx>) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                queue: Vec::new(),
                inflight: HashSet::new(),
                protected: HashSet::new(),
                current: None,
                reading: HashSet::new(),
                slow: false,
                shutdown: false,
            }),
            cv: Condvar::new(),
            cache: Mutex::new(Cache::default()),
            generation: AtomicU64::new(0),
            budget: std::sync::atomic::AtomicUsize::new(budget),
            waker,
            color,
        });
        // 解码本身是 CPU 密集且内部还会用 rayon 并行转换，2~4 个 worker 足够
        let n = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(2, 8) / 2;
        // 0 号线程只管当前图：预加载再忙，翻到的那张也能马上开始读
        for i in 0..n.max(2) + 1 {
            let s = shared.clone();
            std::thread::Builder::new()
                .name(format!("decode-{i}"))
                .spawn(move || worker(s, i == 0))
                .expect("spawn decode worker");
        }
        Self { shared }
    }

    /// 设置当前图与预加载邻居（按优先级从高到低）。会取消所有过期任务。
    pub fn focus(&self, current: &Path, neighbors: &[PathBuf]) {
        let generation = self.shared.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let cached: HashSet<PathBuf> = {
            let c = self.shared.cache.lock();
            std::iter::once(current)
                .chain(neighbors.iter().map(|p| p.as_path()))
                .filter(|p| c.map.get(*p).is_some_and(|e| !matches!(e.slot, Slot::Preview(_))))
                .map(Path::to_path_buf)
                .collect()
        };
        let mut st = self.shared.state.lock();
        st.queue.clear();
        st.protected.clear();
        st.current = Some(current.to_path_buf());
        st.protected.insert(current.to_path_buf());
        st.protected.extend(neighbors.iter().cloned());
        for (prio, p) in std::iter::once(current).chain(neighbors.iter().map(|p| p.as_path())).enumerate() {
            if cached.contains(p) || st.inflight.contains(p) || crate::video::is_video_path(p) {
                continue;
            }
            st.queue.push(Job { path: p.to_path_buf(), generation, priority: prio as u32 });
        }
        // 低优先级在前，pop() 取末尾 → 反向排序
        st.queue.sort_unstable_by_key(|j| std::cmp::Reverse(j.priority));
        drop(st);
        self.shared.cv.notify_all();
    }

    /// 等当前图读完盘（或超时）。机械硬盘上让第一张图先读，再去枚举文件夹
    pub fn wait_current_read(&self) -> impl FnOnce(std::time::Duration) + Send + 'static {
        let s = self.shared.clone();
        move |max| {
            let end = std::time::Instant::now() + max;
            let mut st = s.state.lock();
            while st.current.as_ref().is_some_and(|c| st.reading.contains(c) || st.queue.iter().any(|j| j.path == *c)) {
                if s.cv.wait_until(&mut st, end).timed_out() {
                    break;
                }
            }
        }
    }

    pub fn get(&self, path: &Path) -> Option<Slot> {
        let mut c = self.shared.cache.lock();
        c.clock += 1;
        let clock = c.clock;
        c.map.get_mut(path).map(|e| {
            e.last_used = clock;
            e.slot.clone()
        })
    }

    /// 清空内存缓存（如显示器 ICC 变化、色彩管理开关变化后）
    pub fn clear_cache(&self) {
        let mut c = self.shared.cache.lock();
        c.map.clear();
        c.total = 0;
    }

    /// 文件被删除 / 移走后从缓存中移除
    pub fn forget(&self, path: &Path) {
        let mut c = self.shared.cache.lock();
        if let Some(e) = c.map.remove(path) {
            c.total -= e.bytes;
        }
    }

    pub fn set_budget(&self, bytes: usize) {
        self.shared.budget.store(bytes, Ordering::Relaxed);
    }

    pub fn cached_bytes(&self) -> usize {
        self.shared.cache.lock().total
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.shared.state.lock().shutdown = true;
        self.shared.cv.notify_all();
    }
}

/// 读盘途中（每 1 MB）问一次要不要继续
fn read_step(s: &Shared, path: &Path) -> bool {
    let mut st = s.state.lock();
    loop {
        if st.shutdown || !st.protected.contains(path) {
            // 已经翻走了：在同一把锁里撤掉登记，之后再翻回来会重新排队
            st.inflight.remove(path);
            st.reading.remove(path);
            return false;
        }
        let is_cur = st.current.as_deref() == Some(path);
        // 慢盘上当前图正在读：预加载停下来让路
        if is_cur || !st.slow || !st.current.as_ref().is_some_and(|c| st.reading.contains(c)) {
            return true;
        }
        s.cv.wait_for(&mut st, std::time::Duration::from_millis(50));
    }
}

fn worker(s: Arc<Shared>, primary_only: bool) {
    loop {
        let (job, is_cur) = {
            let mut st = s.state.lock();
            loop {
                if st.shutdown {
                    return;
                }
                let cur = s.generation.load(Ordering::Acquire);
                // 丢弃过期任务
                while st.queue.last().is_some_and(|j| j.generation != cur) {
                    st.queue.pop();
                }
                let cur_busy = st.current.as_ref().is_some_and(|c| st.inflight.contains(c));
                let disk_busy = st.slow && !st.reading.is_empty();
                let can_take = st.queue.last().is_some_and(|j| j.priority == 0 || (!primary_only && !cur_busy && !disk_busy));
                if can_take && let Some(j) = st.queue.pop() {
                    st.inflight.insert(j.path.clone());
                    st.reading.insert(j.path.clone());
                    let is_cur = j.priority == 0;
                    break (j, is_cur);
                }
                s.cv.wait(&mut st);
            }
        };
        // 当前图是大文件：读盘的同时先找一张现成的小图顶上
        if is_cur {
            let s2 = s.clone();
            let path = job.path.clone();
            std::thread::Builder::new()
                .name("early-preview".into())
                .spawn(move || {
                    if let Some(p) = early_preview(&path, &s2.color)
                        && is_current(&s2, &path)
                    {
                        insert_preview(&s2, path, p);
                    }
                })
                .ok();
        }
        let slow = crate::drive::is_slow(&job.path);
        s.state.lock().slow = slow;

        let data = match read_file_with(&job.path, &mut || read_step(&s, &job.path)) {
            Ok(None) => {
                s.cv.notify_all();
                continue; // 中途取消，登记已撤掉
            }
            Ok(Some(d)) => Ok(d),
            Err(e) => Err(e),
        };
        s.state.lock().reading.remove(&job.path);
        s.cv.notify_all();

        let slot = match data {
            Err(e) => Slot::Failed(e.into()),
            Ok(data) => {
                // 当前图（含预加载到一半被翻到的）且是超大 JPEG：先放一张低清预览，让画面立即出现
                if is_current(&s, &job.path)
                    && let Some(p) = quick_preview(&data, &s.color)
                {
                    insert_preview(&s, job.path.clone(), p);
                }
                // 测试用：模拟机械硬盘上读大图很慢
                if let Some(ms) = std::env::var("SV_TEST_DECODE_DELAY_MS").ok().and_then(|v| v.parse::<u64>().ok()) {
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                }
                match decode_data(&job.path, data, &s.color) {
                    Ok(img) => Slot::Ready(Arc::new(img)),
                    Err(e) => Slot::Failed(e.into()),
                }
            }
        };

        let keep = {
            let mut st = s.state.lock();
            st.inflight.remove(&job.path);
            st.protected.contains(&job.path)
        };
        s.cv.notify_all();
        if keep {
            insert(&s, job.path, slot);
            s.waker.wake();
        }
    }
}

fn is_current(s: &Shared, path: &Path) -> bool {
    s.state.lock().current.as_deref() == Some(path)
}

/// 放入低清预览；已经有完整图或更清晰的预览时不动
fn insert_preview(s: &Shared, path: PathBuf, p: DecodedImage) {
    let side = |i: &DecodedImage| i.preview.as_ref().map_or(0, |r| r.width.max(r.height));
    let better = match s.cache.lock().map.get(&path).map(|e| &e.slot) {
        None => true,
        Some(Slot::Preview(old)) => side(&p) > side(old),
        Some(_) => false,
    };
    if better {
        insert(s, path, Slot::Preview(Arc::new(p)));
        s.waker.wake();
    }
}

fn insert(s: &Shared, path: PathBuf, slot: Slot) {
    let bytes = match &slot {
        Slot::Ready(img) | Slot::Preview(img) => img.mem_bytes(),
        Slot::Failed(_) => 64,
    };
    let protected = s.state.lock().protected.clone();
    let mut c = s.cache.lock();
    if matches!(slot, Slot::Preview(_)) && c.map.get(&path).is_some_and(|e| !matches!(e.slot, Slot::Preview(_))) {
        return; // 刚好同时解完了：预览不覆盖完整图
    }
    c.clock += 1;
    let clock = c.clock;
    if let Some(old) = c.map.insert(path, CacheEntry { slot, bytes, last_used: clock }) {
        c.total -= old.bytes;
    }
    c.total += bytes;
    // 超预算：淘汰最久未用且不在保护窗口里的条目
    while c.total > s.budget.load(Ordering::Relaxed) {
        let victim = c
            .map
            .iter()
            .filter(|(p, _)| !protected.contains(*p))
            .min_by_key(|(_, e)| e.last_used)
            .map(|(p, _)| p.clone());
        let Some(v) = victim else { break };
        if let Some(e) = c.map.remove(&v) {
            c.total -= e.bytes;
        }
    }
}
