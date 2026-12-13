//! 视频播放：Windows Media Foundation（Media Engine，帧服务器模式）。
//!
//! 独立线程持有 D3D11 设备与 Media Engine：显卡硬解 → `TransferVideoFrame` 到 BGRA 纹理 →
//! 拷到 Staging 读回 → 转 RGBA 交给 UI 线程上传 wgpu。声音由 Media Engine 自己输出。
//! UI 线程只发命令、取最新帧和状态，永远不会被解码阻塞。

use crate::decode::Rgba;
use crate::util::Waker;
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 支持的视频扩展名（小写）；能否播放取决于系统解码器。
pub const VIDEO_EXTS: &[&str] = &["mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "mts", "m2ts", "3gp"];

pub fn is_video_ext(ext: &str) -> bool {
    VIDEO_EXTS.iter().any(|e| e.eq_ignore_ascii_case(ext))
}

pub fn is_video_path(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(is_video_ext)
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub loaded: bool,
    pub duration: f64,
    pub position: f64,
    pub paused: bool,
    pub ended: bool,
    pub volume: f64,
    pub muted: bool,
    pub rate: f64,
    pub looping: bool,
    /// 正在跳转（含排队中的跳转）
    pub seeking: bool,
    pub has_video: bool,
    pub has_audio: bool,
    pub error: Option<String>,
    /// 帧率（读不到时为 0，调用方按 30 处理）
    pub fps: f64,
    /// 原始分辨率（已按像素宽高比校正前的编码尺寸）
    pub native: (u32, u32),
}

impl Status {
    pub fn fps_or_default(&self) -> f64 {
        if self.fps > 1.0 { self.fps } else { 30.0 }
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
enum Cmd {
    Toggle,
    Rate(f64),
    Step,
    /// true = 暂停，false = 播放
    Pause(bool),
    Loop(bool),
    /// 按原始分辨率抓取当前画面
    Capture(crossbeam_channel::Sender<Result<Rgba, String>>),
    /// (目标秒数, 快速=只跳到关键帧)
    Seek(f64, bool),
    Volume(f64),
    Mute(bool),
    Stop,
}

struct Shared {
    status: Mutex<Status>,
    frame: Mutex<Option<Rgba>>,
    /// UI 用完的帧缓冲，循环使用，避免每帧分配几十 MB
    spare: Mutex<Vec<Vec<u8>>>,
    /// 窗口物理尺寸 (w << 32 | h)：输出分辨率不超过窗口，省读回与上传带宽
    view: std::sync::atomic::AtomicU64,
    waker: Waker,
}

pub struct Player {
    pub path: PathBuf,
    shared: Arc<Shared>,
    tx: crossbeam_channel::Sender<Cmd>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Player {
    pub fn open(path: PathBuf, waker: Waker, volume: f64, muted: bool, looping: bool) -> Self {
        let shared = Arc::new(Shared {
            status: Mutex::new(Status { volume, muted, looping, rate: 1.0, paused: false, ..Default::default() }),
            frame: Mutex::new(None),
            spare: Mutex::new(Vec::new()),
            view: std::sync::atomic::AtomicU64::new(0),
            waker,
        });
        let (tx, rx) = crossbeam_channel::unbounded();
        let s = shared.clone();
        let p = path.clone();
        let thread = std::thread::Builder::new()
            .name("video".into())
            .spawn(move || run(p, s, rx, volume, muted, looping))
            .ok();
        Self { path, shared, tx, thread }
    }

    pub fn status(&self) -> Status {
        self.shared.status.lock().clone()
    }

    pub fn take_frame(&self) -> Option<Rgba> {
        self.shared.frame.lock().take()
    }

    pub fn recycle(&self, f: Rgba) {
        let mut s = self.shared.spare.lock();
        if s.len() < 3 {
            s.push(f.pixels);
        }
    }

    pub fn toggle(&self) {
        let _ = self.tx.send(Cmd::Toggle);
    }
    pub fn set_view_size(&self, w: u32, h: u32) {
        self.shared.view.store(((w as u64) << 32) | h as u64, std::sync::atomic::Ordering::Relaxed);
    }

    /// `fast`：拖动进度条 / 按住方向键时只跳到最近的关键帧，快很多
    pub fn seek(&self, t: f64, fast: bool) {
        {
            let mut st = self.shared.status.lock();
            let t = t.clamp(0.0, st.duration.max(0.0));
            st.position = t; // 立即反映到进度条
            st.ended = false;
        }
        let _ = self.tx.send(Cmd::Seek(t.max(0.0), fast));
    }
    pub fn seek_by(&self, dt: f64, fast: bool) {
        let p = self.shared.status.lock().position;
        self.seek(p + dt, fast);
    }
    pub fn set_volume(&self, v: f64) {
        let v = v.clamp(0.0, 1.0);
        {
            let mut st = self.shared.status.lock();
            st.volume = v;
            if v > 0.0 {
                st.muted = false;
            }
        }
        let _ = self.tx.send(Cmd::Volume(v));
    }
    /// 播放速度 0.25~4
    pub fn set_rate(&self, r: f64) {
        let r = r.clamp(0.25, 4.0);
        self.shared.status.lock().rate = r;
        let _ = self.tx.send(Cmd::Rate(r));
    }
    /// 逐帧：暂停并前进一帧
    pub fn set_paused(&self, p: bool) {
        let _ = self.tx.send(Cmd::Pause(p));
        self.shared.status.lock().paused = p;
    }
    pub fn step(&self) {
        let _ = self.tx.send(Cmd::Step);
    }
    pub fn set_loop(&self, l: bool) {
        self.shared.status.lock().looping = l;
        let _ = self.tx.send(Cmd::Loop(l));
    }
    /// 抓取当前画面（原始分辨率，最长边 ≤ 3840）；结果从返回的通道取
    pub fn capture(&self) -> crossbeam_channel::Receiver<Result<Rgba, String>> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        let _ = self.tx.send(Cmd::Capture(tx));
        rx
    }
    pub fn set_muted(&self, m: bool) {
        self.shared.status.lock().muted = m;
        let _ = self.tx.send(Cmd::Mute(m));
    }
}

impl Player {
    /// 关掉并等线程退出，保证文件句柄已释放（删除 / 重命名 / 移动前用）
    pub fn close_wait(mut self) {
        let _ = self.tx.send(Cmd::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // 平时切换 / 退出视频不等：引擎可能正卡在机械硬盘上读数据，界面不能陪着等，线程收到 Stop 后自己收尾
        let _ = self.tx.send(Cmd::Stop);
        self.thread.take();
    }
}

pub fn format_time(t: f64) -> String {
    let t = if t.is_finite() { t.max(0.0) as u64 } else { 0 };
    let (h, m, s) = (t / 3600, (t / 60) % 60, t % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

#[cfg(not(windows))]
fn run(_path: PathBuf, shared: Arc<Shared>, rx: crossbeam_channel::Receiver<Cmd>, _volume: f64, _muted: bool, _looping: bool) {
    if std::env::var_os("SV_FAKE_VIDEO").is_some() {
        return fake(shared, rx);
    }
    let _ = (Cmd::Toggle, Cmd::Rate(1.0), Cmd::Step, Cmd::Pause(true), Cmd::Loop(false), Cmd::Seek(0.0, false), Cmd::Volume(0.0), Cmd::Mute(false), Cmd::Stop, Cmd::Capture(crossbeam_channel::bounded(1).0));
    shared.status.lock().error = Some(crate::i18n::tr("视频播放仅支持 Windows").into());
    shared.waker.wake();
}

#[cfg(windows)]
fn run(path: PathBuf, shared: Arc<Shared>, rx: crossbeam_channel::Receiver<Cmd>, volume: f64, muted: bool, looping: bool) {
    use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFShutdown, MFStartup};
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
            shared.status.lock().error = Some(crate::tf!("Media Foundation 不可用（{0}）", e));
            shared.waker.wake();
            return;
        }
        if let Some(f) = crate::decode::shellthumb::frame_rate(&path) {
            shared.status.lock().fps = f;
        }
        match win::Engine::new(&path, volume, muted, looping) {
            Ok(mut eng) => eng.run(&shared, &rx),
            Err(e) => {
                log::warn!("视频初始化失败 {}: {e}", path.display());
                shared.status.lock().error = Some(crate::tf!("无法播放视频（{0}）", e));
                shared.waker.wake();
            }
        }
        let _ = MFShutdown();
        if com {
            CoUninitialize();
        }
    }
}

#[cfg(windows)]
mod win {
    use super::{Cmd, Shared};
    use crate::decode::Rgba;
    use rayon::prelude::*;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{HMODULE, RECT};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::core::{BSTR, Interface, implement};

    /// 输出纹理最长边：4K 以上缩到 3840，读回带宽可控
    const MAX_SIDE: u32 = 3840;

    #[derive(Default)]
    struct Events {
        loaded: AtomicBool,
        changed: AtomicBool,
        error: parking_lot::Mutex<Option<(u32, i32)>>,
    }

    #[implement(IMFMediaEngineNotify)]
    struct Notify {
        ev: Arc<Events>,
    }

    impl IMFMediaEngineNotify_Impl for Notify_Impl {
        fn EventNotify(&self, event: u32, param1: usize, param2: u32) -> windows::core::Result<()> {
            let e = MF_MEDIA_ENGINE_EVENT(event as i32);
            if e == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA {
                self.ev.loaded.store(true, Ordering::Release);
            } else if e == MF_MEDIA_ENGINE_EVENT_ERROR {
                *self.ev.error.lock() = Some((param1 as u32, param2 as i32));
            }
            if e == MF_MEDIA_ENGINE_EVENT_FORMATCHANGE {
                self.ev.loaded.store(true, Ordering::Release);
            }
            self.ev.changed.store(true, Ordering::Release);
            Ok(())
        }
    }

    struct Target {
        w: u32,
        h: u32,
        rt: ID3D11Texture2D,
        staging: ID3D11Texture2D,
    }

    pub struct Engine {
        device: ID3D11Device,
        ctx: ID3D11DeviceContext,
        _mgr: IMFDXGIDeviceManager,
        engine: IMFMediaEngine,
        ev: Arc<Events>,
        target: Option<Target>,
        last_pts: Option<i64>,
        native: (u32, u32),
        last_resize: Instant,
    }

    impl Engine {
        pub unsafe fn new(path: &Path, volume: f64, muted: bool, looping: bool) -> windows::core::Result<Self> {
            unsafe {
                let mut device = None;
                let mut ctx = None;
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut ctx),
                )?;
                let device = device.unwrap();
                let ctx = ctx.unwrap();
                if let Ok(mt) = device.cast::<ID3D11Multithread>() {
                    let _ = mt.SetMultithreadProtected(true);
                }
                let mut token = 0u32;
                let mut mgr = None;
                MFCreateDXGIDeviceManager(&mut token, &mut mgr)?;
                let mgr = mgr.unwrap();
                mgr.ResetDevice(&device, token)?;

                let ev = Arc::new(Events::default());
                let notify: IMFMediaEngineNotify = Notify { ev: ev.clone() }.into();
                let mut attrs = None;
                MFCreateAttributes(&mut attrs, 3)?;
                let attrs = attrs.unwrap();
                attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
                attrs.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &mgr)?;
                attrs.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;

                let factory: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
                let engine = factory.CreateInstance(0, &attrs)?;
                let _ = engine.SetVolume(volume);
                let _ = engine.SetMuted(muted);
                let _ = engine.SetLoop(looping);
                engine.SetAutoPlay(true)?;
                engine.SetSource(&BSTR::from(path.to_string_lossy().as_ref()))?;
                Ok(Self { device, ctx, _mgr: mgr, engine, ev, target: None, last_pts: None, native: (0, 0), last_resize: Instant::now() })
            }
        }

        pub unsafe fn run(&mut self, shared: &Shared, rx: &crossbeam_channel::Receiver<Cmd>) {
            let mut last_wake = Instant::now();
            let mut last_paused = true;
            // 跳转合并：拖动 / 连按时只保留最新目标，上一次跳转结束（或超过 300ms）才发下一次
            let mut pending_seek: Option<(f64, bool)> = None;
            let mut seek_sent: Option<Instant> = None;
            let mut seeking = false;
            let (mut frames, mut read_ms, mut stats_at) = (0u32, 0f64, Instant::now());
            'outer: loop {
                let wait = if last_paused && pending_seek.is_none() { 15 } else { 3 };
                let mut cmds = Vec::new();
                match rx.recv_timeout(Duration::from_millis(wait)) {
                    Ok(c) => cmds.push(c),
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                    Err(_) => break,
                }
                while let Ok(c) = rx.try_recv() {
                    cmds.push(c);
                }
                unsafe {
                    for cmd in cmds {
                        match cmd {
                            Cmd::Stop => break 'outer,
                            Cmd::Toggle => {
                                if self.engine.IsPaused().as_bool() || self.engine.IsEnded().as_bool() {
                                    if self.engine.IsEnded().as_bool() {
                                        let _ = self.engine.SetCurrentTime(0.0);
                                    }
                                    let _ = self.engine.Play();
                                } else {
                                    let _ = self.engine.Pause();
                                }
                            }
                            Cmd::Seek(t, fast) => {
                                // 快速跳转后紧跟一次精确跳转（松手）时，以精确为准
                                pending_seek = Some((t, fast));
                            }
                            Cmd::Volume(v) => {
                                let _ = self.engine.SetVolume(v);
                                if v > 0.0 {
                                    let _ = self.engine.SetMuted(false);
                                }
                            }
                            Cmd::Mute(m) => {
                                let _ = self.engine.SetMuted(m);
                            }
                            Cmd::Rate(r) => {
                                let _ = self.engine.SetDefaultPlaybackRate(r);
                                let _ = self.engine.SetPlaybackRate(r);
                            }
                            Cmd::Loop(l) => {
                                let _ = self.engine.SetLoop(l);
                            }
                            Cmd::Capture(tx) => {
                                let r = self.capture().map_err(|e| crate::tf!("截图失败：{0}", e));
                                if let Err(e) = &r {
                                    log::warn!("{e}");
                                }
                                let _ = tx.send(r);
                                shared.waker.wake(); // 暂停时没有新帧唤醒界面，这里主动唤醒
                            }
                            Cmd::Pause(p) => {
                                let _ = if p { self.engine.Pause() } else { self.engine.Play() };
                            }
                            Cmd::Step => {
                                if !self.engine.IsPaused().as_bool() {
                                    let _ = self.engine.Pause();
                                }
                                match self.engine.cast::<IMFMediaEngineEx>() {
                                    Ok(ex) => {
                                        let _ = ex.FrameStep(true);
                                    }
                                    Err(e) => log::warn!("不支持逐帧: {e}"),
                                }
                            }
                        }
                    }
                    let now = Instant::now();
                    let engine_seeking = self.engine.IsSeeking().as_bool();
                    if let Some((t, fast)) = pending_seek {
                        let since = seek_sent.map_or(Duration::MAX, |s| now.duration_since(s));
                        if (!engine_seeking && since > Duration::from_millis(40)) || since > Duration::from_millis(300) {
                            pending_seek = None;
                            seek_sent = Some(now);
                            seeking = true;
                            let ex = if fast { self.engine.cast::<IMFMediaEngineEx>().ok() } else { None };
                            let r = match ex {
                                Some(ex) => ex.SetCurrentTimeEx(t, MF_MEDIA_ENGINE_SEEK_MODE_APPROXIMATE),
                                None => self.engine.SetCurrentTime(t),
                            };
                            if let Err(e) = r {
                                log::warn!("跳转失败 {t:.1}s: {e}");
                            }
                        }
                    } else if seeking && !engine_seeking {
                        seeking = false;
                        if let Some(s) = seek_sent {
                            let ms = now.duration_since(s).as_secs_f64() * 1000.0;
                            if ms > 300.0 {
                                log::info!("视频跳转耗时 {ms:.0} ms");
                            }
                        }
                    }
                    if let Some((code, hr)) = self.ev.error.lock().take() {
                        shared.status.lock().error = Some(error_text(code, hr));
                        shared.waker.wake();
                    }
                    let mut woke = false;
                    if self.ev.loaded.load(Ordering::Acquire) {
                        let view = shared.view.load(Ordering::Relaxed);
                        match self.tick(((view >> 32) as u32, view as u32)) {
                            Ok(Some(f)) => {
                                let t0 = Instant::now();
                                let mut out = shared.spare.lock().pop().unwrap_or_default();
                                match self.read_back(&f, &mut out) {
                                    Ok(rgba) => {
                                        *shared.frame.lock() = Some(rgba);
                                        woke = true;
                                        frames += 1;
                                        read_ms += t0.elapsed().as_secs_f64() * 1000.0;
                                    }
                                    Err(e) => log::warn!("视频帧读回失败: {e}"),
                                }
                            }
                            Ok(None) => {}
                            Err(e) => log::warn!("视频帧传输失败: {e}"),
                        }
                    }
                    if stats_at.elapsed() > Duration::from_secs(5) {
                        if frames > 0 {
                            log::info!("视频 5 秒内 {frames} 帧，读回平均 {:.1} ms", read_ms / frames as f64);
                        }
                        (frames, read_ms, stats_at) = (0, 0.0, Instant::now());
                    }
                    // 状态
                    let paused = self.engine.IsPaused().as_bool();
                    let ended = self.engine.IsEnded().as_bool();
                    {
                        let mut st = shared.status.lock();
                        let changed = st.paused != paused || st.ended != ended || !st.loaded && self.ev.loaded.load(Ordering::Acquire);
                        st.loaded = self.ev.loaded.load(Ordering::Acquire);
                        st.paused = paused;
                        st.ended = ended;
                        let d = self.engine.GetDuration();
                        st.duration = if d.is_finite() { d } else { 0.0 };
                        // 跳转进行中：进度条停在用户拖到的位置，不被引擎旧时间拉回
                        if pending_seek.is_none() && !seeking && !engine_seeking {
                            st.position = self.engine.GetCurrentTime();
                        }
                        st.seeking = pending_seek.is_some() || seeking || engine_seeking;
                        st.has_video = self.engine.HasVideo().as_bool();
                        st.has_audio = self.engine.HasAudio().as_bool();
                        st.volume = self.engine.GetVolume();
                        st.muted = self.engine.GetMuted().as_bool();
                        st.rate = self.engine.GetPlaybackRate();
                        st.native = self.native;
                        woke |= changed || self.ev.changed.swap(false, Ordering::AcqRel);
                    }
                    last_paused = paused || ended;
                    // 没有新画面时（纯音频 / 暂停）也定期刷新时间显示
                    if !last_paused && last_wake.elapsed() > Duration::from_millis(250) {
                        woke = true;
                    }
                    if woke {
                        last_wake = Instant::now();
                        shared.waker.wake();
                    }
                }
            }
            unsafe {
                let _ = self.engine.Shutdown();
            }
        }

        /// 有新帧则拷进渲染目标，返回目标尺寸
        unsafe fn tick(&mut self, view: (u32, u32)) -> windows::core::Result<Option<(u32, u32)>> {
            unsafe {
                if !self.engine.HasVideo().as_bool() {
                    return Ok(None);
                }
                let (mut w, mut h) = (0u32, 0u32);
                self.engine.GetNativeVideoSize(Some(&mut w), Some(&mut h))?;
                if w == 0 || h == 0 {
                    return Ok(None);
                }
                let desired = self.out_size(w, h, view);
                let resize = self.target.as_ref().is_some_and(|t| {
                    // 窗口变化超过 12% 才重建，拖动窗口边缘时不频繁重建
                    let d = (t.w as f64 - desired.0 as f64).abs() / t.w as f64;
                    d > 0.12 || (desired.0 > t.w && d > 0.01 && self.last_resize.elapsed() > Duration::from_millis(400))
                });
                if (w, h) != self.native || self.target.is_none() || (resize && self.last_resize.elapsed() > Duration::from_millis(300)) {
                    self.native = (w, h);
                    self.target = Some(self.make_target(w, h, desired)?);
                    self.last_resize = Instant::now();
                    // 重建后立即补一帧（暂停时也要有画面）
                    let pts = self.engine.OnVideoStreamTick().unwrap_or(0);
                    self.last_pts = Some(pts);
                    let t = self.target.as_ref().unwrap();
                    let dst = RECT { left: 0, top: 0, right: t.w as i32, bottom: t.h as i32 };
                    let border = MFARGB { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbAlpha: 255 };
                    if self.engine.TransferVideoFrame(&t.rt, None, &dst, Some(&border)).is_ok() {
                        return Ok(Some((t.w, t.h)));
                    }
                    self.last_pts = None;
                }
                let pts = match self.engine.OnVideoStreamTick() {
                    Ok(p) => p,
                    Err(_) => return Ok(None),
                };
                if self.last_pts == Some(pts) {
                    return Ok(None);
                }
                self.last_pts = Some(pts);
                let t = self.target.as_ref().unwrap();
                let dst = RECT { left: 0, top: 0, right: t.w as i32, bottom: t.h as i32 };
                let border = MFARGB { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbAlpha: 255 };
                self.engine.TransferVideoFrame(&t.rt, None, &dst, Some(&border))?;
                Ok(Some((t.w, t.h)))
            }
        }

        /// 按原始分辨率抓当前帧（暂停时也可）
        unsafe fn capture(&mut self) -> windows::core::Result<Rgba> {
            unsafe {
                let (w, h) = self.native;
                if w == 0 || h == 0 {
                    return Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL));
                }
                let size = self.out_size(w, h, (0, 0));
                let t = self.make_target(w, h, size)?;
                let dst = RECT { left: 0, top: 0, right: t.w as i32, bottom: t.h as i32 };
                let border = MFARGB { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbAlpha: 255 };
                self.engine.TransferVideoFrame(&t.rt, None, &dst, Some(&border))?;
                let saved = self.target.replace(t);
                let mut buf = Vec::new();
                let r = self.read_back(&size, &mut buf);
                self.target = saved;
                r
            }
        }

        /// 输出尺寸：按显示宽高比修正，最长边 ≤ 3840，且不超过窗口
        fn out_size(&self, nw: u32, nh: u32, view: (u32, u32)) -> (u32, u32) {
            let (mut ax, mut ay) = (0u32, 0u32);
            let mut dw = nw as f64;
            if unsafe { self.engine.GetVideoAspectRatio(Some(&mut ax), Some(&mut ay)) }.is_ok() && ax > 0 && ay > 0 {
                let want = nh as f64 * ax as f64 / ay as f64;
                if (want - dw).abs() / dw > 0.01 {
                    dw = want;
                }
            }
            let mut dh = nh as f64;
            let mut k = (MAX_SIDE as f64 / dw.max(dh)).min(1.0);
            if view.0 >= 320 && view.1 >= 240 {
                k = k.min((view.0 as f64 / dw).min(view.1 as f64 / dh)).max(k.min(0.25));
            }
            dw *= k;
            dh *= k;
            ((dw.round() as u32).max(2) & !1, (dh.round() as u32).max(2) & !1)
        }

        unsafe fn make_target(&self, nw: u32, nh: u32, size: (u32, u32)) -> windows::core::Result<Target> {
            unsafe {
                let (w, h) = size;
                let mut desc = D3D11_TEXTURE2D_DESC {
                    Width: w,
                    Height: h,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                let mut rt = None;
                self.device.CreateTexture2D(&desc, None, Some(&mut rt))?;
                desc.Usage = D3D11_USAGE_STAGING;
                desc.BindFlags = 0;
                desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                let mut staging = None;
                self.device.CreateTexture2D(&desc, None, Some(&mut staging))?;
                log::info!("视频输出 {nw}×{nh} → {w}×{h}");
                Ok(Target { w, h, rt: rt.unwrap(), staging: staging.unwrap() })
            }
        }

        unsafe fn read_back(&self, size: &(u32, u32), buf: &mut Vec<u8>) -> windows::core::Result<Rgba> {
            unsafe {
                let t = self.target.as_ref().unwrap();
                let (w, h) = *size;
                self.ctx.CopyResource(&t.staging, &t.rt);
                let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                self.ctx.Map(&t.staging, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
                let pitch = m.RowPitch as usize;
                let row = w as usize * 4;
                let src = std::slice::from_raw_parts(m.pData as *const u8, pitch * (h as usize - 1) + row);
                let mut pixels = std::mem::take(buf);
                pixels.resize(row * h as usize, 0);
                pixels.par_chunks_mut(row).enumerate().for_each(|(y, dst)| {
                    let s = &src[y * pitch..y * pitch + row];
                    for (d, s) in dst.chunks_exact_mut(4).zip(s.chunks_exact(4)) {
                        d[0] = s[2];
                        d[1] = s[1];
                        d[2] = s[0];
                        d[3] = 255;
                    }
                });
                self.ctx.Unmap(&t.staging, 0);
                Ok(Rgba { width: w, height: h, pixels })
            }
        }
    }

    fn error_text(code: u32, hr: i32) -> String {
        const MF_E_TOPO_CODEC_NOT_FOUND: i32 = 0xC00D5212u32 as i32;
        const MF_E_UNSUPPORTED_BYTESTREAM_TYPE: i32 = 0xC00D36C4u32 as i32;
        log::warn!("视频错误 code={code} hr=0x{:08X}", hr as u32);
        match (code, hr) {
            (_, MF_E_TOPO_CODEC_NOT_FOUND) => {
                crate::i18n::tr("系统缺少这个视频的解码器。H.265/HEVC 需在微软商店安装“HEVC 视频扩展”，AV1 需安装“AV1 视频扩展”").into()
            }
            (_, MF_E_UNSUPPORTED_BYTESTREAM_TYPE) | (4, _) => crate::i18n::tr("Windows 不支持这种视频格式或编码").into(),
            (3, _) => crate::i18n::tr("视频解码出错，文件可能已损坏").into(),
            (5, _) => crate::i18n::tr("视频已加密，无法播放").into(),
            _ => crate::tf!("无法播放（错误 0x{0}）", format!("{:08X}", hr as u32)),
        }
    }
}

/// 开发用：Linux 上模拟一个 60 秒、30fps 的视频，用来测控制条与快捷键
#[cfg(not(windows))]
fn fake(shared: Arc<Shared>, rx: crossbeam_channel::Receiver<Cmd>) {
    use std::time::{Duration, Instant};
    let (w, h) = (1280u32, 720u32);
    let mut last = Instant::now();
    {
        let mut st = shared.status.lock();
        st.loaded = true;
        st.duration = 60.0;
        st.has_video = true;
        st.has_audio = true;
        st.rate = 1.0;
        st.fps = 30.0;
        st.native = (w, h);
    }
    let mut frame_due = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(5)) {
            Ok(Cmd::Stop) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
            Ok(Cmd::Toggle) => {
                let mut st = shared.status.lock();
                if st.ended {
                    st.position = 0.0;
                    st.ended = false;
                    st.paused = false;
                } else {
                    st.paused = !st.paused;
                }
            }
            Ok(Cmd::Seek(t, _)) => shared.status.lock().position = t,
            Ok(Cmd::Step) => {
                let mut st = shared.status.lock();
                st.paused = true;
                st.position += 1.0 / 30.0;
            }
            Ok(Cmd::Pause(p)) => shared.status.lock().paused = p,
            Ok(Cmd::Rate(r)) => shared.status.lock().rate = r,
            Ok(Cmd::Volume(v)) => shared.status.lock().volume = v,
            Ok(Cmd::Mute(m)) => shared.status.lock().muted = m,
            Ok(Cmd::Loop(l)) => shared.status.lock().looping = l,
            Ok(Cmd::Capture(tx)) => {
                let (w, h) = (1280u32, 720u32);
                let mut px = vec![255u8; (w * h * 4) as usize];
                for (i, p) in px.chunks_exact_mut(4).enumerate() {
                    let (x, y) = (i as u32 % w, i as u32 / w);
                    p[0] = (x * 255 / w) as u8;
                    p[1] = (y * 255 / h) as u8;
                    p[2] = 160;
                }
                let _ = tx.send(Ok(Rgba { width: w, height: h, pixels: px }));
                shared.waker.wake();
            }
            Err(_) => {}
        }
        let now = Instant::now();
        let dt = now.duration_since(last).as_secs_f64();
        last = now;
        let pos = {
            let mut st = shared.status.lock();
            if !st.paused && !st.ended {
                st.position += dt * st.rate;
                if st.position >= st.duration {
                    if st.looping { st.position = 0.0 } else { st.position = st.duration; st.ended = true; }
                }
            }
            st.position
        };
        if now >= frame_due {
            frame_due = now + Duration::from_millis(33);
            let mut px = shared.spare.lock().pop().unwrap_or_default();
            px.resize((w * h * 4) as usize, 0);
            let off = (pos * 200.0) as u32;
            for y in 0..h {
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    px[i] = ((x + off) % 256) as u8;
                    px[i + 1] = ((y * 255) / h) as u8;
                    px[i + 2] = 160;
                    px[i + 3] = 255;
                }
            }
            *shared.frame.lock() = Some(Rgba { width: w, height: h, pixels: px });
            shared.waker.wake();
        }
    }
}

// ───────────────────────── 进度条悬停预览 ─────────────────────────

/// 第二个轻量读取器：只解关键帧、直接缩到 320 宽，不影响正在播放的引擎
pub struct Preview {
    slot: Arc<Mutex<Option<(f64, Rgba)>>>,
    tx: crossbeam_channel::Sender<Option<f64>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

pub const PREVIEW_W: u32 = 320;

impl Preview {
    pub fn open(path: PathBuf, waker: Waker) -> Self {
        let slot = Arc::new(Mutex::new(None));
        let (tx, rx) = crossbeam_channel::unbounded();
        let s = slot.clone();
        let thread = std::thread::Builder::new().name("video-preview".into()).spawn(move || preview_run(path, s, rx, waker)).ok();
        Self { slot, tx, thread }
    }
    /// 请求某个时间点的预览（只保留最新请求）
    pub fn request(&self, t: f64) {
        let _ = self.tx.send(Some(t));
    }
    pub fn take(&self) -> Option<(f64, Rgba)> {
        self.slot.lock().take()
    }
}

impl Preview {
    /// 关掉并等线程退出（保证文件句柄已释放；删除 / 重命名 / 拖出前用）
    pub fn close_wait(mut self) {
        let _ = self.tx.send(None);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        // 不等：线程可能正卡在机械硬盘上读帧，界面线程不能陪着等。它收到 None 后自己退出。
        let _ = self.tx.send(None);
        self.thread.take();
    }
}

/// 取最新的请求；None = 退出
fn latest(rx: &crossbeam_channel::Receiver<Option<f64>>) -> Option<f64> {
    let mut t = rx.recv().ok()??;
    while let Ok(m) = rx.try_recv() {
        t = m?;
    }
    Some(t)
}

#[cfg(not(windows))]
fn preview_run(_path: PathBuf, slot: Arc<Mutex<Option<(f64, Rgba)>>>, rx: crossbeam_channel::Receiver<Option<f64>>, waker: Waker) {
    if std::env::var_os("SV_FAKE_VIDEO").is_none() {
        return;
    }
    while let Some(t) = latest(&rx) {
        std::thread::sleep(std::time::Duration::from_millis(60));
        let (w, h) = (PREVIEW_W, 180);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let off = (t * 200.0) as u32;
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                px[i] = ((x * 4 + off) % 256) as u8;
                px[i + 1] = ((y * 255) / h) as u8;
                px[i + 2] = 160;
                px[i + 3] = 255;
            }
        }
        *slot.lock() = Some((t, Rgba { width: w, height: h, pixels: px }));
        waker.wake();
    }
}

#[cfg(windows)]
fn preview_run(path: PathBuf, slot: Arc<Mutex<Option<(f64, Rgba)>>>, rx: crossbeam_channel::Receiver<Option<f64>>, waker: Waker) {
    use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFShutdown, MFStartup};
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        if MFStartup(MF_VERSION, MFSTARTUP_FULL).is_ok() {
            match win_preview::Reader::new(&path) {
                Ok(r) => {
                    while let Some(t) = latest(&rx) {
                        match r.frame_at(t) {
                            Ok(Some(img)) => {
                                *slot.lock() = Some((t, img));
                                waker.wake();
                            }
                            Ok(None) => {}
                            Err(e) => log::warn!("预览帧失败 {t:.1}s: {e}"),
                        }
                    }
                }
                Err(e) => {
                    log::warn!("预览读取器初始化失败: {e}");
                    while latest(&rx).is_some() {}
                }
            }
            let _ = MFShutdown();
        }
        if com {
            CoUninitialize();
        }
    }
}

#[cfg(windows)]
mod win_preview {
    use super::PREVIEW_W;
    use crate::decode::Rgba;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::core::{GUID, Interface, PCWSTR};

    const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;

    pub struct Reader {
        reader: IMFSourceReader,
        _mgr: Option<IMFDXGIDeviceManager>,
        size: (u32, u32),
    }

    impl Reader {
        pub unsafe fn new(path: &Path) -> windows::core::Result<Self> {
            unsafe {
                let mut attrs = None;
                MFCreateAttributes(&mut attrs, 4)?;
                let attrs = attrs.unwrap();
                // 显卡解码（HEVC 等扩展往往只有硬解）
                let mut mgr = None;
                let mut device = None;
                if D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    None,
                )
                .is_ok()
                    && let Some(device) = device
                {
                    if let Ok(mt) = device.cast::<ID3D11Multithread>() {
                        let _ = mt.SetMultithreadProtected(true);
                    }
                    let mut token = 0u32;
                    let mut m = None;
                    if MFCreateDXGIDeviceManager(&mut token, &mut m).is_ok()
                        && let Some(m) = m
                        && m.ResetDevice(&device, token).is_ok()
                    {
                        attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &m)?;
                        attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
                        mgr = Some(m);
                    }
                }
                attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
                let w: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
                let reader = MFCreateSourceReaderFromURL(PCWSTR(w.as_ptr()), &attrs)?;
                let _ = reader.SetStreamSelection(ALL, false);
                reader.SetStreamSelection(VIDEO, true)?;
                let native = reader.GetNativeMediaType(VIDEO, 0)?;
                let fs = native.GetUINT64(&MF_MT_FRAME_SIZE)?;
                let (nw, nh) = ((fs >> 32) as u32, fs as u32);
                let pw = PREVIEW_W.min(nw.max(2)) & !1;
                let ph = ((pw as f64 * nh as f64 / nw.max(1) as f64).round() as u32).max(2) & !1;
                let out = MFCreateMediaType()?;
                out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
                out.SetUINT64(&MF_MT_FRAME_SIZE, ((pw as u64) << 32) | ph as u64)?;
                reader.SetCurrentMediaType(VIDEO, None, &out)?;
                let cur = reader.GetCurrentMediaType(VIDEO)?;
                let fs = cur.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(((pw as u64) << 32) | ph as u64);
                Ok(Self { reader, _mgr: mgr, size: ((fs >> 32) as u32, fs as u32) })
            }
        }

        /// 跳到 t 之前最近的关键帧并解出这一帧
        pub unsafe fn frame_at(&self, t: f64) -> windows::core::Result<Option<Rgba>> {
            unsafe {
                let pos = PROPVARIANT::from((t.max(0.0) * 1e7) as i64);
                self.reader.SetCurrentPosition(&GUID::zeroed(), &pos)?;
                let mut flags = 0u32;
                let mut sample: Option<IMFSample> = None;
                for _ in 0..4 {
                    self.reader.ReadSample(VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample))?;
                    if sample.is_some() || flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                        break;
                    }
                }
                let Some(sample) = sample else { return Ok(None) };
                let buf = sample.ConvertToContiguousBuffer()?;
                let (w, h) = self.size;
                let row = w as usize * 4;
                let mut pixels = vec![0u8; row * h as usize];
                let mut copy = |base: *const u8, pitch: isize| {
                    for y in 0..h as usize {
                        let src = std::slice::from_raw_parts(base.offset(y as isize * pitch), row);
                        let dst = &mut pixels[y * row..(y + 1) * row];
                        for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                            d[0] = s[2];
                            d[1] = s[1];
                            d[2] = s[0];
                            d[3] = 255;
                        }
                    }
                };
                if let Ok(b2) = buf.cast::<IMF2DBuffer>() {
                    let mut p: *mut u8 = std::ptr::null_mut();
                    let mut pitch = 0i32;
                    b2.Lock2D(&mut p, &mut pitch)?;
                    copy(p, pitch as isize);
                    let _ = b2.Unlock2D();
                } else {
                    let mut p: *mut u8 = std::ptr::null_mut();
                    let mut len = 0u32;
                    buf.Lock(&mut p, None, Some(&mut len))?;
                    if (len as usize) >= row * h as usize {
                        copy(p, row as isize);
                    }
                    let _ = buf.Unlock();
                }
                Ok(Some(Rgba { width: w, height: h, pixels }))
            }
        }
    }
}
