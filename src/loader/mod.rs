//! 后台解码线程池 + 字节预算 LRU 缓存 + Generation 取消。
//!
//! - `focus()` 每次调用 generation+1，清空旧队列：快速连切时过期任务直接丢弃，不会堆积。
//! - 当前图优先级最高（0），邻居按距离递增排队：+1, -1, +2, +3, -2, +4 …
//! - 缓存按字节计费（默认 4 GB），只淘汰不在当前"保护窗口"内的条目。

use crate::decode::{DecodedImage, decode_data, quick_preview, read_file};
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
    /// 当前图正在解码：此时不启动预加载，避免与首图争抢磁盘与内存带宽
    primary_busy: bool,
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
                primary_busy: false,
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
        for i in 0..n.max(2) {
            let s = shared.clone();
            std::thread::Builder::new()
                .name(format!("decode-{i}"))
                .spawn(move || worker(s))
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

fn worker(s: Arc<Shared>) {
    loop {
        let job = {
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
                let can_take = st.queue.last().is_some_and(|j| j.priority == 0 || !st.primary_busy);
                if can_take && let Some(j) = st.queue.pop() {
                    st.inflight.insert(j.path.clone());
                    if j.priority == 0 {
                        st.primary_busy = true;
                    }
                    break j;
                }
                s.cv.wait(&mut st);
            }
        };

        let slot = match read_file(&job.path) {
            Err(e) => Slot::Failed(e.into()),
            Ok(data) => {
                // 当前图且是超大 JPEG：先放一张低清预览，让画面立即出现
                if job.priority == 0
                    && s.generation.load(Ordering::Acquire) == job.generation
                    && let Some(p) = quick_preview(&data, &s.color)
                {
                    insert(&s, job.path.clone(), Slot::Preview(Arc::new(p)));
                    s.waker.wake();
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
            if job.priority == 0 {
                st.primary_busy = false;
            }
            st.protected.contains(&job.path)
        };
        s.cv.notify_all();
        if keep {
            insert(&s, job.path, slot);
            s.waker.wake();
        }
    }
}

fn insert(s: &Shared, path: PathBuf, slot: Slot) {
    let bytes = match &slot {
        Slot::Ready(img) | Slot::Preview(img) => img.mem_bytes(),
        Slot::Failed(_) => 64,
    };
    let protected = s.state.lock().protected.clone();
    let mut c = s.cache.lock();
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
