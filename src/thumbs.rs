//! 缩略图后台生成：
//! 1. 先查 redb 缓存（命中只需解一张小 JPEG，约 1ms）；
//! 2. 未命中：Windows 用 WIC 缩放解码（JPEG 走 DCT 域缩放，极快），失败再走自带解码器后缩小；
//! 3. 编码为 JPEG 攒批写回 redb。
//!
//! UI 每帧把“可见区域缺的缩略图”整体替换进队列，滚动时旧请求自动作废。
//! 可见区域以外的整个文件夹用“预热”请求（warm）：只生成并写进磁盘缓存，不把像素送回界面，
//! 这样上万张图的文件夹也不会让界面不停地建纹理、丢纹理。

use crate::decode::Rgba;
use crate::store::{ThumbStore, thumb_key};
use crate::util::Waker;
use crossbeam_channel::{Receiver, Sender, unbounded};
use parking_lot::{Condvar, Mutex};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 缩略图最长边（物理像素）
pub const THUMB_PX: u32 = 384;

#[derive(Clone, Debug)]
pub struct ThumbReq {
    pub path: PathBuf,
    pub modified: u64,
    pub size: u64,
    /// 只预热磁盘缓存，不回传图像
    pub warm: bool,
}

pub struct ThumbDone {
    pub path: PathBuf,
    pub img: Option<Rgba>,
    /// 临时的低清图（EXIF 小缩略图），稍后会被清晰版替换
    pub provisional: bool,
    /// 视频时长（秒）
    pub duration: Option<f64>,
    /// 预热请求完成（img 恒为 None）
    pub warm: bool,
}

/// 同时读整张图的线程数：固态硬盘 4 路；机械硬盘多路并发读会来回寻道，反而更慢，只给 2 路
const MAX_FULL_READS: u32 = 4;
const MAX_FULL_READS_SLOW: u32 = 2;
/// 小于这个大小的 JPEG 直接完整生成，不走“先出预览”两段式
const QUICK_MIN_BYTES: u64 = 3 * 1024 * 1024;

#[derive(Default)]
struct Queues {
    /// 第一段：查缓存 / 读文件头里的内嵌预览（只读几百 KB）
    quick: VecDeque<ThumbReq>,
    /// 第二段：读整张图生成清晰缩略图
    slow: VecDeque<ThumbReq>,
    /// 整个文件夹的预热（只在前两队都空、且在浏览页时做）
    warm: VecDeque<ThumbReq>,
}

struct Shared {
    queue: Mutex<Queues>,
    cv: Condvar,
    inflight: Mutex<HashSet<PathBuf>>,
    /// 已做过第一段、还需要第二段的
    checked: Mutex<HashSet<PathBuf>>,
    reads: Mutex<u32>,
    warm_active: std::sync::atomic::AtomicBool,
    #[cfg_attr(not(windows), allow(dead_code))]
    shell_hits: std::sync::atomic::AtomicU32,
    reads_cv: Condvar,
    store: Arc<ThumbStore>,
    waker: Waker,
    tx: Sender<ThumbDone>,
    writes: Sender<(String, Vec<u8>)>,
}

pub struct Thumbs {
    shared: Arc<Shared>,
    pub rx: Receiver<ThumbDone>,
    pub store: Arc<ThumbStore>,
}

impl Thumbs {
    pub fn new(waker: Waker, budget_mb: u64, cache_dir: &str) -> Self {
        let store = Arc::new(ThumbStore::open_lazy(cache_dir));
        let (tx, rx) = unbounded();
        let (wtx, wrx) = unbounded::<(String, Vec<u8>)>();
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queues::default()),
            cv: Condvar::new(),
            inflight: Mutex::new(HashSet::new()),
            checked: Mutex::new(HashSet::new()),
            reads: Mutex::new(0),
            warm_active: std::sync::atomic::AtomicBool::new(true),
            shell_hits: std::sync::atomic::AtomicU32::new(0),
            reads_cv: Condvar::new(),
            store: store.clone(),
            waker,
            tx,
            writes: wtx,
        });
        // 写入线程：攒批提交，启动时顺带淘汰超限缓存
        {
            let store = store.clone();
            std::thread::Builder::new()
                .name("thumb-db".into())
                .spawn(move || {
                    store.open_now();
                    store.prune(budget_mb * 1_048_576);
                    let mut batch = Vec::new();
                    loop {
                        match wrx.recv_timeout(Duration::from_millis(400)) {
                            Ok(item) => {
                                batch.push(item);
                                if batch.len() >= 48 {
                                    store.put_many(&batch);
                                    batch.clear();
                                }
                            }
                            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                                store.put_many(&batch);
                                batch.clear();
                            }
                            Err(_) => {
                                store.put_many(&batch);
                                break;
                            }
                        }
                    }
                })
                .expect("spawn thumb-db");
        }
        // 解码是 CPU 密集的：用一半核心（2~8 个）；读盘另有 MAX_FULL_READS 限流
        let n = (std::thread::available_parallelism().map_or(4, |n| n.get()) / 2).clamp(2, 8);
        for i in 0..n {
            let s = shared.clone();
            std::thread::Builder::new().name(format!("thumb-{i}")).spawn(move || worker(s)).expect("spawn thumb worker");
        }
        Self { shared, rx, store }
    }

    /// 换一批预热（整个文件夹，进文件夹 / 过滤变化时调用一次）
    pub fn warm(&self, list: Vec<ThumbReq>) {
        let mut q = self.shared.queue.lock();
        q.warm = list.into_iter().map(|r| ThumbReq { warm: true, ..r }).collect();
        let any = !q.warm.is_empty();
        drop(q);
        if any {
            self.shared.cv.notify_all();
        }
    }

    /// 只在浏览页预热；看图时停下，把硬盘让给当前图片
    pub fn set_warm_active(&self, on: bool) {
        use std::sync::atomic::Ordering;
        if self.shared.warm_active.swap(on, Ordering::AcqRel) != on && on {
            let _q = self.shared.queue.lock();
            self.shared.cv.notify_all();
        }
    }

    /// 用新的需求列表替换队列（按优先级排好，靠前的先做）
    pub fn want(&self, list: Vec<ThumbReq>) {
        let inflight = self.shared.inflight.lock();
        let checked = self.shared.checked.lock();
        let mut q = self.shared.queue.lock();
        q.quick.clear();
        q.slow.clear();
        for r in list {
            if inflight.contains(&r.path) {
                continue;
            }
            if checked.contains(&r.path) {
                q.slow.push_back(r);
            } else {
                q.quick.push_back(r);
            }
        }
        let any = !q.quick.is_empty() || !q.slow.is_empty();
        drop(q);
        drop(checked);
        drop(inflight);
        if any {
            self.shared.cv.notify_all();
        }
    }
}

fn worker(s: Arc<Shared>) {
    loop {
        let (req, quick) = {
            let mut q = s.queue.lock();
            loop {
                if let Some(r) = q.quick.pop_front() {
                    break (r, true);
                }
                if let Some(r) = q.slow.pop_front() {
                    break (r, false);
                }
                if s.warm_active.load(std::sync::atomic::Ordering::Acquire)
                    && let Some(r) = q.warm.pop_front()
                {
                    break (r, false);
                }
                s.cv.wait(&mut q);
            }
        };
        if !s.inflight.lock().insert(req.path.clone()) {
            continue;
        }
        let done = if req.warm {
            Some(warm_stage(&s, &req))
        } else if quick {
            quick_stage(&s, &req)
        } else {
            Some(full_stage(&s, &req))
        };
        s.inflight.lock().remove(&req.path);
        match done {
            Some(d) => {
                let _ = s.tx.send(d);
            }
            None => {
                // 需要第二段：排到慢队列末尾（UI 下一次 want 会按可见顺序重排）
                s.checked.lock().insert(req.path.clone());
                s.queue.lock().slow.push_back(req);
                s.cv.notify_one();
            }
        }
        s.waker.wake();
    }
}

fn is_jpeg_path(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| ["jpg", "jpeg", "jpe", "jfif"].iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// 预热：磁盘缓存里没有就生成一份写进去；只回一个“完成”信号
fn warm_stage(s: &Shared, r: &ThumbReq) -> ThumbDone {
    let done = |duration| ThumbDone { path: r.path.clone(), img: None, provisional: false, duration, warm: true };
    let key = thumb_key(&r.path, r.modified, r.size);
    if s.store.contains(&key) {
        return done(None);
    }
    let d = if crate::video::is_video_path(&r.path) {
        video_thumb(s, r)
    } else if let Some(d) = quick_stage(s, r)
        && d.img.is_some()
    {
        d
    } else {
        full_stage(s, r)
    };
    done(d.duration)
}

/// 第一段：缓存 → 内嵌 MPF 大预览（直接是清晰版）→ EXIF 小缩略图（先顶上，返回 None 进第二段）
fn quick_stage(s: &Shared, r: &ThumbReq) -> Option<ThumbDone> {
    if crate::video::is_video_path(&r.path) {
        return Some(video_thumb(s, r));
    }
    let key = thumb_key(&r.path, r.modified, r.size);
    if let Some(jpg) = s.store.get(&key)
        && let Ok((img, _)) = crate::decode::jpeg::decode(&jpg)
    {
        return Some(ThumbDone { path: r.path.clone(), img: Some(img), provisional: false, duration: None, warm: false });
    }
    let t0 = Instant::now();
    // Windows 资源管理器已经生成过的缩略图：不读原图
    // 大文件，或者在机械硬盘上（读一个小文件也要几百毫秒的寻道）：先看系统缓存
    #[cfg(windows)]
    if (r.size >= QUICK_MIN_BYTES || crate::drive::is_slow(&r.path))
        && let Some(img) = crate::decode::shellthumb::cached(&r.path, THUMB_PX)
        && img.width.max(img.height) >= 200
    {
        let img = fit(img);
        if let Some(jpg) = encode_jpeg(&img) {
            let _ = s.writes.send((key, jpg));
        }
        let n = s.shell_hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if n < 3 {
            log::info!("系统缩略图缓存命中：{} {:.0} ms", file_name(&r.path), t0.elapsed().as_secs_f32() * 1000.0);
        }
        return Some(ThumbDone { path: r.path.clone(), img: Some(img), provisional: false, duration: None, warm: false });
    }
    if !is_jpeg_path(&r.path) || r.size < QUICK_MIN_BYTES {
        return Some(full_stage(s, r));
    }
    let head = read_range(&r.path, 0, 256 * 1024)?;
    let emb = crate::decode::embedded::scan(&head);
    if let Some((off, len)) = emb.mpf_preview
        && let Some(data) = read_range(&r.path, off, len as usize)
        && let Ok((img, _)) = crate::decode::jpeg::decode(&data)
        && img.width.max(img.height) >= 640
    {
        // 预览自己带 EXIF 时 decode 已按它旋转；否则按主图方向
        let own_exif = crate::decode::embedded::scan(&data[..data.len().min(64 * 1024)]).orientation != 1;
        let img = fit(img);
        let img = if own_exif { img } else { crate::decode::orient::apply(img, emb.orientation) };
        if let Some(jpg) = encode_jpeg(&img) {
            let _ = s.writes.send((key, jpg));
        }
        log::info!("缩略图用 MPF 预览：{} {:.0} ms", file_name(&r.path), t0.elapsed().as_secs_f32() * 1000.0);
        return Some(ThumbDone { path: r.path.clone(), img: Some(img), provisional: false, duration: None, warm: false });
    }
    if emb.exif_thumb.is_none() {
        log::info!("{}：没有内嵌预览，需读整图", file_name(&r.path));
    }
    if !r.warm
        && let Some(t) = &emb.exif_thumb
        && let Ok((img, _)) = crate::decode::jpeg::decode(t)
    {
        let img = crate::decode::orient::apply(img, emb.orientation);
        let _ = s.tx.send(ThumbDone { path: r.path.clone(), img: Some(img), provisional: true, duration: None, warm: false });
        s.waker.wake();
    }
    None
}

/// 视频封面：交给系统的缩略图处理程序（和资源管理器看到的一样），绝不读整个文件
fn video_thumb(s: &Shared, r: &ThumbReq) -> ThumbDone {
    #[cfg(windows)]
    let duration = crate::decode::shellthumb::duration(&r.path);
    #[cfg(not(windows))]
    let duration = std::env::var_os("SV_FAKE_VIDEO").map(|_| 60.0);
    let key = thumb_key(&r.path, r.modified, r.size);
    if let Some(jpg) = s.store.get(&key)
        && let Ok((img, _)) = crate::decode::jpeg::decode(&jpg)
    {
        return ThumbDone { path: r.path.clone(), img: Some(img), provisional: false, duration, warm: false };
    }
    #[cfg(windows)]
    {
        let t0 = Instant::now();
        if let Some(img) = crate::decode::shellthumb::get(&r.path, THUMB_PX, false) {
            let img = fit(img);
            if let Some(jpg) = encode_jpeg(&img) {
                let _ = s.writes.send((key, jpg));
            }
            if t0.elapsed().as_millis() > 300 {
                log::info!("视频封面慢：{} {:.0} ms", file_name(&r.path), t0.elapsed().as_secs_f32() * 1000.0);
            }
            return ThumbDone { path: r.path.clone(), img: Some(img), provisional: false, duration, warm: false };
        }
        log::info!("视频封面取不到：{}", file_name(&r.path));
    }
    ThumbDone { path: r.path.clone(), img: None, provisional: false, duration, warm: false }
}

/// 第二段：读整张图生成清晰缩略图并写缓存
fn full_stage(s: &Shared, r: &ThumbReq) -> ThumbDone {
    if crate::video::is_video_path(&r.path) {
        return video_thumb(s, r);
    }
    let key = thumb_key(&r.path, r.modified, r.size);
    let img = generate(s, &r.path, r.warm);
    if let Some(i) = &img
        && let Some(jpg) = encode_jpeg(i)
    {
        let _ = s.writes.send((key, jpg));
    }
    s.checked.lock().remove(&r.path);
    ThumbDone { path: r.path.clone(), img, provisional: false, duration: None, warm: false }
}

fn read_range(path: &Path, off: u64, len: usize) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    if off > 0 {
        f.seek(SeekFrom::Start(off)).ok()?;
    }
    let mut buf = Vec::with_capacity(len);
    f.take(len as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

fn fit(img: Rgba) -> Rgba {
    if img.width.max(img.height) > THUMB_PX { crate::decode::resample::box_downscale_to_fit(&img, THUMB_PX) } else { img }
}

/// 读整个文件；同一时刻最多 MAX_FULL_READS 路。预热只在没有别的整图读取时才读（机械硬盘让给可见区域）
fn gated_read(s: &Shared, path: &Path, warm: bool) -> (Option<Vec<u8>>, Duration) {
    let t = Instant::now();
    let slow = crate::drive::is_slow(path);
    let max = match (warm, slow) {
        (true, true) => 1,
        (true, false) => 2,
        (false, true) => MAX_FULL_READS_SLOW,
        (false, false) => MAX_FULL_READS,
    };
    {
        let mut n = s.reads.lock();
        while *n >= max {
            s.reads_cv.wait(&mut n);
        }
        *n += 1;
    }
    let wait = t.elapsed();
    let r = std::fs::read(path).ok();
    *s.reads.lock() -= 1;
    s.reads_cv.notify_all();
    (r, wait)
}

#[cfg_attr(not(windows), allow(unused_labels, unused_variables))]
fn generate(s: &Shared, path: &Path, warm: bool) -> Option<Rgba> {
    let t0 = Instant::now();
    let (data, wait) = gated_read(s, path, warm);
    let data = data?;
    let t_read = t0.elapsed() - wait;
    let is_jpeg = data.starts_with(&[0xFF, 0xD8, 0xFF]);
    let is_png = data.starts_with(b"\x89PNG");
    let (img, how) = 'done: {
        #[cfg(windows)]
        {
            if is_jpeg {
                // JPEG：DCT 域缩小，大图比完整解码快数倍
                let o = crate::decode::jpeg::probe(&data).map_or(1, |p| p.2);
                if let Ok(img) = crate::decode::wic::decode_jpeg_scaled(&data, THUMB_PX) {
                    break 'done (Some(crate::decode::orient::apply(fit(img), o)), "wic-dct");
                }
                if let Ok(img) = crate::decode::wic::decode_scaled(&data, THUMB_PX) {
                    break 'done (Some(crate::decode::orient::apply(img, o)), "wic");
                }
            } else if !is_png
                && let Ok(img) = crate::decode::wic::decode_scaled(&data, THUMB_PX)
            {
                break 'done (Some(img), "wic");
            }
        }
        // PNG 走自带解码器（fdeflate 解压比 WIC 快），其余格式兜底
        let d = crate::decode::decode_bytes(&data).ok();
        (d.map(|d| fit(d.rgba)), "own")
    };
    let ms = (t0.elapsed() - wait).as_secs_f32() * 1000.0;
    if ms > 250.0 {
        let dims = if is_jpeg { crate::decode::jpeg::probe(&data).map(|p| format!("{}x{}", p.0, p.1)).unwrap_or_default() } else { String::new() };
        let progressive = is_jpeg && is_progressive(&data);
        log::info!(
            "缩略图慢：{} ({:.1} MB {dims}{}, {how}) 排队 {:.0} ms · 读取 {:.0} ms · 解码 {:.0} ms",
            path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(),
            data.len() as f32 / 1_048_576.0,
            if progressive { crate::i18n::tr(" 渐进式") } else { "" },
            wait.as_secs_f32() * 1000.0,
            t_read.as_secs_f32() * 1000.0,
            ms - t_read.as_secs_f32() * 1000.0
        );
    }
    img
}

/// 透明像素先合成到深色底再存 JPEG
fn encode_jpeg(img: &Rgba) -> Option<Vec<u8>> {
    let bg = [28u16, 28, 32];
    let rgb: Vec<u8> = img
        .pixels
        .chunks_exact(4)
        .flat_map(|p| {
            let a = p[3] as u16;
            [0, 1, 2].map(|i| ((p[i] as u16 * a + bg[i] * (255 - a) + 127) / 255) as u8)
        })
        .collect();
    let mut out = Vec::with_capacity(rgb.len() / 8);
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 84);
    image::ImageEncoder::write_image(enc, &rgb, img.width, img.height, image::ExtendedColorType::Rgb8).ok()?;
    Some(out)
}

/// 渐进式 JPEG（SOF2）：DCT 域缩小对它帮助有限
fn is_progressive(d: &[u8]) -> bool {
    let mut p = 2usize;
    while p + 4 <= d.len() && d[p] == 0xFF {
        let m = d[p + 1];
        if m == 0xC2 {
            return true;
        }
        if m == 0xC0 || m == 0xC1 || m == 0xDA {
            return false;
        }
        p += 2 + u16::from_be_bytes([d[p + 2], d[p + 3]]) as usize;
    }
    false
}
