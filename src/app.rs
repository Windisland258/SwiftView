//! 应用主循环：窗口 / 输入 / 状态机。UI 线程只做事件分发与 GPU 提交，所有 I/O 与解码都在后台线程。

use crate::browser::{BAction, Browser, Listing};
use crate::color::ColorCtx;
use crate::config::{Config, WindowState};
use crate::winpos::{self, Rect};
use crate::menu::{MenuAction, MenuCtx, RenameOut, RenameState};
use crate::store::FolderSorts;
use crate::thumbs::Thumbs;
use crate::decode::DecodedImage;
use crate::meta::Metadata;
use crate::ops::{Action, Ops, Outcome};
use crate::gpu::Gpu;
use crate::gpu::image::{ImageRenderer, ViewParams};
use crate::hud::{self, HudInfo, Toast};
use crate::loader::{Loader, Slot};
use crate::scan::{self, DirEntry, FileEntry, ScanResult, SortSpec};
use crate::util::Waker;
use crate::view::{Mode, V2, View, ZoomAnim, fit_scale, hold_view};
use crossbeam_channel::Receiver;
use egui_wgpu::wgpu;
use egui_winit::winit;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{CursorIcon, Fullscreen, ResizeDirection, Window, WindowId};

#[derive(Debug, Clone, Copy)]
pub enum UserEvent {
    Wake,
}

const WHEEL_STEP: f32 = 1.2;
/// 预加载窗口：前 4 张、后 2 张，按距离交错
const PRELOAD_ORDER: [isize; 6] = [1, -1, 2, 3, -2, 4];
const DOUBLE_CLICK: Duration = Duration::from_millis(350);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Screen {
    Browser,
    Viewer,
    Compare,
}

fn viewer_menu_id() -> egui::Id {
    egui::Id::unique("viewer-menu")
}

struct Gfx {
    window: Arc<Window>,
    gpu: Gpu,
    egui_ctx: egui::Context,
    egui_state: egui_winit::State,
    egui_renderer: egui_wgpu::Renderer,
    images: ImageRenderer,
    /// 对比模式每格一个渲染器（按需创建）
    cmp: Vec<ImageRenderer>,
}

struct Hold {
    restore: View,
}

struct AnimState {
    frame: usize,
    next: Instant,
}

pub struct App {
    waker: Waker,
    loader: Loader,
    color: Arc<ColorCtx>,
    cfg: Config,
    ops: Ops,
    started: Instant,

    drawer_open: bool,
    drawer_by_hover: bool,
    meta: Option<Arc<Metadata>>,
    meta_rx: Option<(PathBuf, Receiver<Metadata>)>,
    monitor_name: Option<String>,
    /// 缓存被清空（如 ICC 变化）后，当前显示的纹理需要换成新解码结果
    stale_shown: bool,
    play: Option<AnimState>,
    zoom_badge: Option<Instant>,
    loading_since: Instant,
    last_mouse: Instant,
    cursor_hidden: bool,
    /// 指针停在关闭 / 翻页按钮上
    nav_hover: bool,
    pending_restore: Vec<(FileEntry, usize)>,

    scan_rx: Option<Receiver<ScanResult>>,
    font_rx: Option<Receiver<Vec<Vec<u8>>>>,
    scanning: bool,
    files: Vec<FileEntry>,
    index: Option<usize>,
    current: Option<PathBuf>,
    current_size: Option<u64>,
    shown: Option<Arc<DecodedImage>>,
    error: Option<Arc<str>>,

    gfx: Option<Gfx>,
    view: View,
    hold: Option<Hold>,
    panning: Option<V2>,
    zoom_anim: Option<ZoomAnim>,
    cursor: V2,
    mods: ModifiersState,
    last_press: Option<(Instant, V2)>,
    edge_dir: Option<ResizeDirection>,

    hud_visible: bool,
    debug_visible: bool,
    toast: Option<Toast>,
    perf_scan: Option<String>,
    perf_frame: Option<String>,

    screen: Screen,
    browser: Browser,
    thumbs: Thumbs,
    sorts: FolderSorts,
    /// 当前列出的文件夹（None = 主页）
    dir: Option<PathBuf>,
    dirs: Vec<DirEntry>,
    sort: SortSpec,
    files_gen: u64,
    settings_open: bool,
    /// F1 快捷键一览
    help_open: bool,
    rename: Option<RenameState>,
    viewer_menu: Option<egui::Pos2>,
    clip_rx: Option<Receiver<Result<String, String>>>,
    last_normal: Option<WindowState>,
    /// 后台准备中的 GPU（建窗口时取走）
    early_gpu: Option<Receiver<crate::gpu::Early>>,
    /// 启动时打开的文件：后台读文件头拿尺寸
    probe_rx: Option<Receiver<crate::probe::Probe>>,
    /// 建窗口时还不知道图片尺寸，等知道了再贴合一次
    fit_pending: bool,
    /// 窗口是按图片开的（值为当时的大小）：不记成“上次的窗口”，回到浏览页时换回浏览的大小
    auto_size: Option<PhysicalSize<u32>>,
    exit_requested: bool,

    video: Option<crate::video::Player>,
    video_status: crate::video::Status,
    /// 正在显示的最后一帧（用于 Ctrl+C 复制画面）
    video_frame: Option<crate::decode::Rgba>,
    /// 在视频上按下左键：松开时切换播放，拖动超过阈值则改为拖窗口
    video_press: Option<V2>,
    /// 控制条被悬停 / 拖动
    video_bar_engaged: bool,
    /// 刚由按键切换了界面：这一帧不把按键再交给 egui（否则浏览页会把 Enter 当“打开”）
    swallow_keys: bool,
    /// 视频上传统计（帧数, 总耗时 ms, 起始）
    video_upload: (u32, f64, Instant),
    video_preview: Option<crate::video::Preview>,
    preview_tex: Option<egui::TextureHandle>,
    preview_want: Option<f64>,
    seek_since: Option<Instant>,
    capture_rx: Option<(crate::shot::ShotJob, Receiver<Result<crate::decode::Rgba, String>>)>,
    capture_saved_rx: Option<Receiver<Result<PathBuf, String>>>,
    /// 截图后的静默重扫：不弹性能提示
    quiet_rescan: bool,
    keymap: crate::keymap::Keymap,
    marks: crate::marks::Marks,
    history: crate::history::History,
    /// 卡顿诊断：上一帧以来收到的缩略图数 / 上次记日志的时间
    perf_thumbs: usize,
    /// 浏览页第一次按 Esc 的时间（2 秒内再按才退出）
    exit_armed: Option<Instant>,
    perf_logged: Option<Instant>,
    csv_rx: Option<Receiver<Result<PathBuf, String>>>,
    settings_ui: crate::settings::UiState,
    /// 按住“前进”键：短按松手 +5 秒，长按临时 3 倍速
    fwd_hold: Option<FwdHold>,
    /// 连续后退一帧时以上一次的目标为基准（引擎位置还没更新）
    step_back_at: Option<(Instant, f64)>,
    /// 当前视频的入点 / 出点
    clip: (Option<f64>, Option<f64>),
    cut_rx: Option<Receiver<Result<PathBuf, String>>>,
    /// 浏览页悬停扫帧：(视频, 预览读取器, 正在等的段号)
    scrub: Option<(PathBuf, crate::video::Preview, Option<usize>)>,
    /// 自定义主题背景图：(已加载的路径, 纹理)
    backdrop: Option<(String, egui::TextureHandle)>,
    backdrop_rx: Option<(String, Receiver<Option<crate::decode::Rgba>>)>,
    compare: Option<crate::compare::Compare>,
    /// 从对比模式单独打开的图：返回时回到对比
    cmp_back: bool,
    /// 拖出结束后补一个松开鼠标事件给 egui（松开被系统拖放循环吃掉了）
    inject_release: bool,
    /// 本程序自己拖出的文件（拖回自己窗口 = 内部移动）
    own_drag: Option<(std::collections::HashSet<PathBuf>, Instant)>,
    /// 外部拖入：正在悬停的文件
    drop_hover: Option<Vec<PathBuf>>,
    /// 已松手、等这一轮事件收齐再处理的文件，和松手时的位置 / 按键
    pending_drop: Vec<PathBuf>,
    drop_at: (Option<(f32, f32)>, (bool, bool)),
    /// 系统文件操作（拖入 / 粘贴 / 删除文件夹）的结果
    fop_tx: crossbeam_channel::Sender<FileOpDone>,
    fop_rx: Receiver<FileOpDone>,
    /// 新建文件夹后等重扫完成再进入重命名
    rename_after_scan: Option<PathBuf>,
    /// 粘贴图片写完后重扫
    paste_rescan: bool,
}

struct FileOpDone {
    kind: crate::shell::OpKind,
    n: usize,
    dest: Option<PathBuf>,
    result: Result<bool, String>,
}

struct FwdHold {
    code: KeyCode,
    since: Instant,
    boosted: bool,
    prev_rate: f64,
    was_paused: bool,
}

const SPEED_PRESETS: [f64; 5] = [0.5, 1.0, 1.5, 2.0, 3.0];
const HOLD_BOOST_MS: u64 = 250;

fn fmt_rate(r: f64) -> String {
    let s = format!("{r:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

thread_local! {
    static PERF_MARKS: std::cell::RefCell<Vec<(&'static str, Instant)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// 卡顿诊断：记下这一帧走到某一步的时间
fn perf_mark(name: &'static str) {
    PERF_MARKS.with(|m| m.borrow_mut().push((name, Instant::now())));
}

impl App {
    pub fn new(waker: Waker, loader: Loader, color: Arc<ColorCtx>, cfg: Config, started: Instant, early_gpu: Receiver<crate::gpu::Early>) -> Self {
        let thumbs = Thumbs::new(waker.clone(), cfg.thumb_cache_mb, &cfg.cache_dir);
        let keymap = crate::keymap::Keymap::build(&cfg.keys);
        cfg.apply_theme(false);
        let history = crate::history::History::load(cfg.history);
        let browser = Browser::new(waker.clone());
        let (fop_tx, fop_rx) = crossbeam_channel::unbounded();
        Self {
            ops: Ops::new(waker.clone()),
            waker,
            loader,
            color,
            cfg,
            started,
            drawer_open: false,
            drawer_by_hover: false,
            meta: None,
            meta_rx: None,
            monitor_name: None,
            stale_shown: false,
            play: None,
            zoom_badge: None,
            loading_since: Instant::now(),
            last_mouse: Instant::now(),
            cursor_hidden: false,
            nav_hover: false,
            pending_restore: Vec::new(),
            scan_rx: None,
            font_rx: Some(crate::fonts::load_async()),
            scanning: false,
            files: Vec::new(),
            index: None,
            current: None,
            current_size: None,
            shown: None,
            error: None,
            gfx: None,
            view: View::default(),
            hold: None,
            panning: None,
            zoom_anim: None,
            cursor: V2::new(0.0, 0.0),
            mods: ModifiersState::empty(),
            last_press: None,
            edge_dir: None,
            hud_visible: true,
            debug_visible: false,
            toast: None,
            perf_scan: None,
            perf_frame: None,
            screen: Screen::Browser,
            browser,
            thumbs,
            sorts: FolderSorts::load(),
            dir: None,
            dirs: Vec::new(),
            sort: SortSpec::default(),
            files_gen: 0,
            settings_open: false,
            help_open: false,
            rename: None,
            viewer_menu: None,
            clip_rx: None,
            last_normal: None,
            early_gpu: Some(early_gpu),
            probe_rx: None,
            fit_pending: false,
            auto_size: None,
            exit_requested: false,
            video: None,
            video_status: Default::default(),
            video_frame: None,
            video_press: None,
            video_bar_engaged: false,
            swallow_keys: false,
            video_upload: (0, 0.0, Instant::now()),
            video_preview: None,
            preview_tex: None,
            preview_want: None,
            seek_since: None,
            capture_rx: None,
            capture_saved_rx: None,
            quiet_rescan: false,
            keymap,
            marks: crate::marks::Marks::load(),
            history,
            perf_thumbs: 0,
            exit_armed: None,
            perf_logged: None,
            csv_rx: None,
            settings_ui: Default::default(),
            fwd_hold: None,
            step_back_at: None,
            clip: (None, None),
            cut_rx: None,
            scrub: None,
            backdrop: None,
            backdrop_rx: None,
            compare: None,
            cmp_back: false,
            inject_release: false,
            own_drag: None,
            drop_hover: None,
            pending_drop: Vec::new(),
            drop_at: (None, (false, false)),
            fop_tx,
            fop_rx,
            rename_after_scan: None,
            paste_rescan: false,
        }
    }

    // ───────────────────────── 打开 / 导航 ─────────────────────────

    /// 启动参数。看扩展名就知道是图片 / 视频的，不在界面线程上碰磁盘：
    /// 机械硬盘休眠时查一次属性要等它转起来，窗口会好几秒出不来。
    pub fn open_arg(&mut self, path: PathBuf) {
        let path = std::path::absolute(&path).unwrap_or(path);
        if !path.extension().and_then(|e| e.to_str()).is_some_and(scan::is_listed_ext) {
            self.open_path(path);
        } else {
            self.open_file(path);
        }
        if self.screen == Screen::Viewer
            && let Some(p) = self.current.clone()
        {
            self.fit_pending = self.cfg.fit_window;
            self.probe_rx = Some(crate::probe::spawn(p, self.waker.clone()));
        }
    }

    /// 打开文件或文件夹。文件：立即最高优先级解码，同时后台扫描同目录（互不等待）。
    /// 文件夹 → 浏览模式；文件 → 看图模式。
    pub fn open_path(&mut self, path: PathBuf) {
        let path = std::path::absolute(&path).unwrap_or(path);
        if path.is_dir() {
            self.history.add(&path, true);
            self.browse_to(path, true);
        } else {
            self.open_file(path);
        }
        self.request_redraw();
    }

    fn open_file(&mut self, path: PathBuf) {
        self.remember_file(&path);
        self.screen = Screen::Viewer;
        self.files.clear();
        self.dirs.clear();
        self.index = None;
        self.files_gen += 1;
        self.set_current(path.clone(), None);
        if let Some(dir) = path.parent() {
            let prev = self.dir.clone();
            self.browser.entered(prev, dir, true);
            self.start_scan(dir.to_path_buf());
        }
    }

    fn start_scan(&mut self, dir: PathBuf) {
        self.scanning = true;
        self.sort = self.sorts.get(&dir);
        self.dir = Some(dir.clone());
        self.scan_rx = Some(scan::spawn_scan(dir, self.sort, self.waker.clone(), (self.screen == Screen::Viewer).then(|| self.loader.wait_current_read())));
    }

    /// 浏览模式进入某个文件夹
    fn browse_to(&mut self, dir: PathBuf, record: bool) {
        self.thumbs.warm(Vec::new());
        self.screen = Screen::Browser;
        let prev = self.dir.clone();
        self.browser.entered(prev, &dir, record);
        self.files.clear();
        self.dirs.clear();
        self.index = None;
        self.files_gen += 1;
        self.start_scan(dir);
        self.request_redraw();
    }

    fn go_home(&mut self) {
        self.go_home_inner(true);
    }

    fn go_home_inner(&mut self, record: bool) {
        self.thumbs.warm(Vec::new());
        let prev = self.dir.take();
        if let Some(p) = prev {
            self.browser.entered(Some(p), Path::new(""), record);
        }
        self.screen = Screen::Browser;
        self.scan_rx = None;
        self.scanning = false;
        self.files.clear();
        self.dirs.clear();
        self.index = None;
        self.files_gen += 1;
        self.thumbs.want(Vec::new());
        self.request_redraw();
    }

    /// 看图 → 浏览，选中当前图
    fn back_to_browser(&mut self) {
        if std::mem::take(&mut self.cmp_back) && self.compare.is_some() {
            // 从对比里单独打开的：回到对比
            self.stop_video();
            self.hold = None;
            self.panning = None;
            self.screen = Screen::Compare;
            self.swallow_keys = true;
            self.cmp_focus();
            self.request_redraw();
            return;
        }
        self.compare = None;
        self.screen = Screen::Browser;
        self.swallow_keys = true;
        self.stop_video();
        self.hold = None;
        self.panning = None;
        self.browser.reveal(self.current.clone());
        self.browser.resend_wants();
        if self.cursor_hidden
            && let Some(g) = &self.gfx
        {
            g.window.set_cursor_visible(true);
            self.cursor_hidden = false;
        }
        self.request_redraw();
    }

    /// 浏览 → 看图，打开 files[i]
    fn open_index(&mut self, i: usize) {
        let Some(e) = self.files.get(i) else { return };
        let path = e.path.clone();
        self.remember_file(&path);
        self.screen = Screen::Viewer;
        // 看图时暂停后台缩略图，把硬盘让给当前图
        self.thumbs.want(Vec::new());
        if self.current.as_ref() == Some(&path) && self.index == Some(i) && !crate::video::is_video_path(&path) {
            self.refocus_loader();
            self.refit_or_clamp();
            self.request_redraw();
            return;
        }
        // 从浏览模式进入：不和上一次看的图做淡入淡出
        if let Some(g) = self.gfx.as_mut()
            && g.images.current_path() != Some(&path)
        {
            g.images.clear();
            self.shown = None;
        }
        self.index = None;
        if self.current.as_ref() == Some(&path) {
            self.current = None; // 视频：重新打开播放器
        }
        self.go_to(i);
    }

    // ───────────────────────── 视频 ─────────────────────────

    /// 停止播放并释放文件（删除 / 重命名 / 移动前必须调用）
    fn stop_video(&mut self) {
        self.stop_video_inner(false);
    }

    /// `wait`：等播放线程完全退出（文件句柄释放）
    fn stop_video_inner(&mut self, wait: bool) {
        self.remember_video_pos();
        self.video_preview = None;
        self.preview_tex = None;
        self.preview_want = None;
        self.seek_since = None;
        if let Some(v) = self.video.take() {
            self.cfg.video_volume = self.video_status.volume.clamp(0.0, 1.0);
            self.cfg.video_muted = self.video_status.muted;
            if wait {
                v.close_wait();
            } else {
                drop(v);
            }
        }
        self.video_press = None;
        self.fwd_hold = None;
        self.step_back_at = None;
        self.clip = (None, None);
    }

    /// 最近：文件所在文件夹 + 文件本身
    fn remember_file(&mut self, path: &Path) {
        if let Some(d) = path.parent() {
            self.history.add(d, true);
        }
        self.history.add(path, false);
    }

    /// 历史记录开着时记住视频看到哪儿
    fn remember_video_pos(&mut self) {
        if let Some(v) = &self.video {
            let st = v.status();
            if st.loaded && st.error.is_none() {
                self.history.set_position(&v.path, st.position, st.duration);
            }
        }
    }

    fn release_file(&mut self, p: &Path) {
        if self.video.as_ref().is_some_and(|v| v.path == p) {
            if let Some(pv) = self.video_preview.take() {
                pv.close_wait();
            }
            self.stop_video_inner(true);
        }
        if self.scrub.as_ref().is_some_and(|s| s.0 == p)
            && let Some((_, pv, _)) = self.scrub.take()
        {
            pv.close_wait();
        }
    }

    /// 取视频线程的最新帧与状态，上传 GPU
    fn poll_video(&mut self) {
        let Some(v) = self.video.as_ref() else { return };
        let st = v.status();
        let frame = v.take_frame();
        let path = v.path.clone();
        let changed = st.paused != self.video_status.paused
            || st.ended != self.video_status.ended
            || st.error != self.video_status.error
            || st.seeking != self.video_status.seeking;
        let just_ended = st.ended && !self.video_status.ended && !st.looping;
        if st.loaded && !self.video_status.loaded && st.error.is_none() && st.position < 1.0
            && let Some(t) = self.history.position(&path)
            && t < st.duration - 1.0
        {
            if let Some(v) = &self.video {
                v.seek(t, false);
            }
            self.toast(crate::tf!("从 {0} 继续播放", crate::shot::clock(t)));
        }
        if st.seeking {
            self.seek_since.get_or_insert_with(Instant::now);
        } else {
            self.seek_since = None;
        }
        if let (Some(pv), Some(g)) = (&self.video_preview, &self.gfx)
            && let Some((_, img)) = pv.take()
        {
            let ci = egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.pixels);
            self.preview_tex = Some(g.egui_ctx.load_texture("video-preview", ci, egui::TextureOptions::LINEAR));
            self.request_redraw();
        }
        if just_ended && self.cfg.video_autonext && self.screen == Screen::Viewer {
            self.video_status = st;
            self.next_video();
            return;
        }
        if st.loaded && st.native.0 > 0 && st.native.1 > 0 {
            self.fit_window_late(st.native);
        }
        let moved = (st.position - self.video_status.position).abs() > 0.2;
        self.video_status = st.clone();
        if let Some(e) = st.error {
            if self.error.as_deref() != Some(e.as_str()) {
                self.error = Some(e.into());
                if let Some(g) = self.gfx.as_mut() {
                    g.images.clear();
                }
                self.shown = None;
                self.request_redraw();
            }
            return;
        }
        if st.loaded && !st.has_video && self.shown.is_none() {
            // 纯音频：给一个占位画面以显示控制条
            self.error = None;
        }
        let Some(f) = frame else {
            if changed || moved {
                self.request_redraw();
            }
            return;
        };
        let Some(g) = self.gfx.as_mut() else {
            if let Some(v) = &self.video {
                v.recycle(f);
            }
            return;
        };
        if let Some(v) = &self.video {
            // 放大超过窗口时按画面实际显示尺寸要帧（最高到原始分辨率），避免发糊
            let (ww, wh) = (g.gpu.config.width, g.gpu.config.height);
            let (dw, dh) = match &self.shown {
                Some(s) if self.view.mode == Mode::Manual => ((s.full.width as f32 * self.view.scale) as u32, (s.full.height as f32 * self.view.scale) as u32),
                _ => (0, 0),
            };
            v.set_view_size(ww.max(dw), wh.max(dh));
        }
        let same_path = g.images.current_path() == Some(&path);
        let same = same_path && self.shown.as_ref().is_some_and(|s| s.full.width == f.width && s.full.height == f.height);
        let old_w = self.shown.as_ref().filter(|_| same_path).map(|s| s.full.width);
        if same {
            let t0 = Instant::now();
            g.images.set_frame(&g.gpu.device, &g.gpu.queue, &f);
            self.video_upload.0 += 1;
            self.video_upload.1 += t0.elapsed().as_secs_f64() * 1000.0;
            if self.video_upload.2.elapsed() > Duration::from_secs(5) {
                let (n, ms, _) = self.video_upload;
                log::info!("视频上传 5 秒内 {n} 帧，平均 {:.1} ms（{}×{}）", ms / n.max(1) as f64, f.width, f.height);
                self.video_upload = (0, 0.0, Instant::now());
            }
        } else {
            let fade = (!same_path && g.images.image.is_some() && self.cfg.crossfade).then_some((self.view.origin_arr(), self.view.scale));
            let img = Arc::new(DecodedImage {
                full: f.clone(),
                icc: None,
                color_managed: false,
                anim: None,
                provisional: false,
                preview: None,
                format: crate::i18n::tr("视频"),
                file_size: self.current_size.unwrap_or(0),
                decode_ms: 0.0,
            });
            g.images.set_image(&g.gpu.device, &g.gpu.queue, path, img.clone(), fade);
            if !same_path || self.view.mode == Mode::Fit {
                self.view = View::fit(V2::new(f.width as f32, f.height as f32), win_size(&g.gpu));
            } else if let Some(ow) = old_w.filter(|w| *w > 0 && *w != f.width) {
                // 输出分辨率变了：换算缩放比例，画面在屏幕上的大小和位置不变
                self.view.scale *= ow as f32 / f.width as f32;
            }
            self.shown = Some(img);
            self.error = None;
            if self.perf_frame.is_none() {
                self.perf_frame = Some(crate::tf!("视频首帧 {0:.0} ms", self.started.elapsed().as_secs_f64() * 1000.0));
            }
        }
        if let Some(old) = self.video_frame.replace(f)
            && let Some(v) = &self.video
        {
            v.recycle(old);
        }
        self.request_redraw();
    }

    fn on_video_bar(&mut self, o: crate::videobar::BarOut) {
        match o.hover_time {
            Some(t) if self.video.is_some() => {
                let step = (self.video_status.duration / 300.0).max(1.0);
                let q = (t / step).round() * step;
                if self.preview_want != Some(q) {
                    self.preview_want = Some(q);
                    if self.video_preview.is_none()
                        && let Some(v) = &self.video
                    {
                        self.video_preview = Some(crate::video::Preview::open(v.path.clone(), self.waker.clone()));
                    }
                    if let Some(p) = &self.video_preview {
                        p.request(q);
                    }
                }
            }
            _ => {
                if self.preview_want.take().is_some() {
                    self.preview_tex = None;
                }
            }
        }
        let engaged = o.engaged;
        if engaged != self.video_bar_engaged {
            self.video_bar_engaged = engaged;
            self.request_redraw();
        }
        let Some(v) = self.video.as_ref() else { return };
        let mut any = false;
        if o.toggle {
            v.toggle();
            any = true;
        }
        if let Some((t, fast)) = o.seek {
            v.seek(t, fast);
            self.video_status.position = t;
            any = true;
        }
        if let Some(vol) = o.volume {
            v.set_volume(vol);
            self.video_status.volume = vol;
            self.video_status.muted = false;
            self.cfg.video_volume = vol;
            self.cfg.video_muted = false;
            any = true;
        }
        if let Some(m) = o.mute {
            v.set_muted(m);
            self.video_status.muted = m;
            self.cfg.video_muted = m;
            any = true;
        }
        if o.loop_toggle {
            let l = !self.video_status.looping;
            v.set_loop(l);
            self.video_status.looping = l;
            self.cfg.video_loop = l;
            any = true;
        }
        if o.rate_reset {
            v.set_rate(1.0);
            self.video_status.rate = 1.0;
            any = true;
        }
        if any {
            self.last_mouse = Instant::now();
            self.request_redraw();
        }
    }

    /// 播完自动跳到列表里的下一个视频
    fn next_video(&mut self) {
        let Some(i) = self.index else { return };
        match self.files.iter().enumerate().skip(i + 1).find(|(_, e)| crate::video::is_video_path(&e.path)) {
            Some((j, _)) => self.go_to(j),
            None => self.toast(crate::i18n::tr("已经是最后一个视频")),
        }
    }

    /// 截图：marked = 带时间轴叠加层。截图同时在当前位置打一个标记
    fn screenshot(&mut self, marked: bool) {
        let (Some(v), Some(cur)) = (self.video.as_ref(), self.current.clone()) else { return };
        if self.capture_rx.is_some() {
            return; // 上一张还没取到帧
        }
        let pos = self.video_status.position;
        let rx = v.capture();
        self.marks.add(&cur, pos);
        let job = crate::shot::ShotJob {
            markers: self.marks.markers(&cur).to_vec(),
            video: cur,
            pos,
            duration: self.video_status.duration,
            marked,
            opts: crate::shot::ShotOpts { place: self.cfg.shot_place, custom_dir: self.cfg.shot_dir.clone(), jpg: self.cfg.shot_jpg },
        };
        self.capture_rx = Some((job, rx));
    }

    fn add_marker(&mut self) {
        let Some(cur) = self.current.clone() else { return };
        let t = self.video_status.position;
        if self.marks.add(&cur, t) {
            let n = self.marks.markers(&cur).len();
            self.video_osd(crate::tf!("已打点 {0} · 共 {1} 个", crate::shot::clock(t), n));
        } else {
            self.video_osd(crate::i18n::tr("这里已经有标记了"));
        }
    }

    fn remove_marker(&mut self) {
        let Some(cur) = self.current.clone() else { return };
        match self.marks.remove_near(&cur, self.video_status.position, 2.0) {
            Some(t) => self.video_osd(crate::tf!("已删除标记 {0}", crate::shot::clock(t))),
            None => self.video_osd(crate::i18n::tr("附近 2 秒内没有标记")),
        }
    }

    fn jump_marker(&mut self, forward: bool) {
        let (Some(cur), Some(v)) = (self.current.clone(), self.video.as_ref()) else { return };
        match self.marks.neighbor(&cur, self.video_status.position, forward) {
            Some(t) => {
                v.seek(t, false);
                self.video_status.position = t;
                let all = self.marks.markers(&cur);
                let i = all.iter().position(|x| *x == t).unwrap_or(0);
                self.video_osd(crate::tf!("标记 {0}/{1} · {2}", i + 1, all.len(), crate::shot::clock(t)));
            }
            None if self.marks.markers(&cur).is_empty() => self.video_osd(crate::i18n::tr("还没有标记（按 B 打点）")),
            None => self.video_osd(if forward { crate::i18n::tr("已是最后一个标记") } else { crate::i18n::tr("已是第一个标记") }),
        }
    }

    fn export_markers(&mut self, path: PathBuf) {
        let ms = self.marks.markers(&path).to_vec();
        if ms.is_empty() {
            self.toast(crate::i18n::tr("这个视频还没有标记"));
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let fps = crate::shot::video_fps(&path);
            let _ = tx.send(crate::shot::export_csv(&path, &ms, fps));
            waker.wake();
        });
        self.csv_rx = Some(rx);
    }

    fn poll_capture(&mut self) {
        if let Some(rx) = &self.capture_saved_rx
            && let Ok(r) = rx.try_recv()
        {
            self.capture_saved_rx = None;
            match r {
                Ok(out) => {
                    log::info!("截图已保存：{}", out.display());
                    let name = out.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let place = match out.parent().and_then(|p| p.file_name()) {
                        Some(n) if n == "_screenshots" => crate::i18n::tr("_screenshots 文件夹"),
                        _ => crate::i18n::tr("截图文件夹"),
                    };
                    self.toast(crate::tf!("已截图并打点 · {0}（{1}）", name, place));
                    // 截图落在当前文件夹或它的子文件夹里：重新扫描，让它出现在列表里
                    if let Some(d) = self.dir.clone()
                        && (out.parent() == Some(d.as_path()) || out.parent().and_then(Path::parent) == Some(d.as_path()))
                    {
                        self.quiet_rescan = true;
                        self.start_scan(d);
                    }
                }
                Err(e) => {
                    log::warn!("{e}");
                    self.toast(e);
                }
            }
        }
        if let Some(rx) = &self.cut_rx
            && let Ok(r) = rx.try_recv()
        {
            self.cut_rx = None;
            match r {
                Ok(out) => {
                    log::info!("片段已导出：{}", out.display());
                    let name = out.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    self.toast(crate::tf!("已导出片段 {0}（_clips 文件夹）", name));
                    if let Some(d) = self.dir.clone()
                        && out.parent().and_then(Path::parent) == Some(d.as_path())
                    {
                        self.quiet_rescan = true;
                        self.start_scan(d);
                    }
                }
                Err(e) => {
                    log::warn!("{e}");
                    self.toast(e);
                }
            }
        }
        if let Some(rx) = &self.csv_rx
            && let Ok(r) = rx.try_recv()
        {
            self.csv_rx = None;
            match r {
                Ok(out) => {
                    log::info!("标记已导出：{}", out.display());
                    let name = out.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    self.toast(crate::tf!("已导出 {0}（在视频旁边）", name));
                    if let Some(d) = self.dir.clone()
                        && out.parent() == Some(d.as_path())
                    {
                        self.quiet_rescan = true;
                        self.start_scan(d);
                    }
                }
                Err(e) => self.toast(e),
            }
        }
        let Some((_, rx)) = &self.capture_rx else { return };
        let Ok(r) = rx.try_recv() else { return };
        let Some((job, _)) = self.capture_rx.take() else { return };
        let img = match r {
            Ok(i) => i,
            Err(e) => {
                self.toast(e);
                return;
            }
        };
        let (tx, rx) = crossbeam_channel::bounded(1);
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::shot::save(&job, img));
            waker.wake();
        });
        self.capture_saved_rx = Some(rx);
    }

    fn video_osd(&mut self, s: impl Into<String>) {
        self.toast(s);
    }

    /// 执行快捷键动作（看图 / 看视频界面）。返回 false 表示这个动作在当前界面不适用
    fn do_act(&mut self, act: crate::keymap::Act, repeat: bool) -> bool {
        use crate::keymap::Act as A;
        if let Some(v) = self.video.as_ref() {
            let st = &self.video_status;
            let seek = |d: f64| (d, crate::tf!("{0} {1:.0} 秒{2}", if d < 0.0 { "◀" } else { "" }, d.abs(), if d > 0.0 { " ▶" } else { "" }));
            let handled = match act {
                A::PlayPause => {
                    v.toggle();
                    let resume = st.paused || st.ended;
                    self.video_status.paused = !resume;
                    self.video_osd(if resume { crate::i18n::tr("播放") } else { crate::i18n::tr("暂停") });
                    true
                }
                A::Back5 | A::Fwd5 | A::Back1 | A::Fwd1 | A::Back30 | A::Fwd30 => {
                    let d = match act {
                        A::Back5 => -5.0,
                        A::Fwd5 => 5.0,
                        A::Back1 => -1.0,
                        A::Fwd1 => 1.0,
                        A::Back30 => -30.0,
                        _ => 30.0,
                    };
                    let (d, msg) = seek(d);
                    v.seek_by(d, repeat);
                    self.video_osd(msg.trim().to_string());
                    true
                }
                A::VolUp => {
                    self.change_volume(0.05);
                    true
                }
                A::VolDown => {
                    self.change_volume(-0.05);
                    true
                }
                A::Mute => {
                    let m = !st.muted;
                    v.set_muted(m);
                    self.cfg.video_muted = m;
                    self.video_status.muted = m;
                    self.video_osd(if m { crate::i18n::tr("静音") } else { crate::i18n::tr("取消静音") });
                    true
                }
                A::SpeedUp | A::SpeedDown | A::SpeedReset => {
                    let r = match act {
                        A::SpeedUp => ((st.rate + 0.1) * 10.0).round() / 10.0,
                        A::SpeedDown => ((st.rate - 0.1) * 10.0).round() / 10.0,
                        _ => 1.0,
                    }
                    .clamp(0.3, 4.0);
                    v.set_rate(r);
                    self.video_status.rate = r;
                    self.video_osd(crate::tf!("速度 {0:.1}×", r));
                    true
                }
                A::FrameFwd => {
                    v.step();
                    self.step_back_at = None;
                    self.video_osd(crate::i18n::tr("下一帧"));
                    true
                }
                A::FrameBack => {
                    // Media Foundation 只能向前逐帧：后退 = 暂停后精确跳到上一帧的中段
                    let fps = st.fps_or_default();
                    let base = match self.step_back_at {
                        Some((t0, pos)) if t0.elapsed() < Duration::from_millis(800) => pos,
                        _ => st.position,
                    };
                    let k = (base * fps + 0.3).floor();
                    let target = ((k - 1.0).max(0.0) + 0.3) / fps;
                    if !st.paused {
                        v.set_paused(true);
                    }
                    v.seek(target, false);
                    self.video_status.paused = true;
                    self.video_status.position = target;
                    self.step_back_at = Some((Instant::now(), target));
                    self.video_osd(crate::i18n::tr("上一帧"));
                    true
                }
                A::SpeedNext | A::SpeedPrev => {
                    let r = st.rate;
                    let nr = if act == A::SpeedNext {
                        SPEED_PRESETS.iter().copied().find(|p| *p > r + 0.01).unwrap_or(SPEED_PRESETS[4])
                    } else {
                        SPEED_PRESETS.iter().rev().copied().find(|p| *p < r - 0.01).unwrap_or(SPEED_PRESETS[0])
                    };
                    v.set_rate(nr);
                    self.video_status.rate = nr;
                    self.video_osd(crate::tf!("速度 {0}×", fmt_rate(nr)));
                    true
                }
                A::ClipIn | A::ClipOut => {
                    let t = st.position;
                    if act == A::ClipIn {
                        self.clip.0 = Some(t);
                        if self.clip.1.is_some_and(|o| o <= t + 0.05) {
                            self.clip.1 = None;
                        }
                        self.video_osd(crate::tf!("入点 {0}", crate::shot::clock(t)));
                    } else {
                        self.clip.1 = Some(t);
                        if self.clip.0.is_some_and(|i| i >= t - 0.05) {
                            self.clip.0 = None;
                        }
                        self.video_osd(crate::tf!("出点 {0}", crate::shot::clock(t)));
                    }
                    true
                }
                A::ClipClear => {
                    self.clip = (None, None);
                    self.video_osd(crate::i18n::tr("已清除入出点"));
                    true
                }
                A::ClipExport if !repeat => {
                    self.export_clip();
                    true
                }
                A::ClipExport => true,
                A::Loop => {
                    let l = !st.looping;
                    v.set_loop(l);
                    self.cfg.video_loop = l;
                    self.video_status.looping = l;
                    self.video_osd(if l { crate::i18n::tr("循环播放：开") } else { crate::i18n::tr("循环播放：关") });
                    true
                }
                A::ShotMarked | A::ShotClean if !repeat => {
                    self.screenshot(act == A::ShotMarked);
                    true
                }
                A::MarkAdd if !repeat => {
                    self.add_marker();
                    true
                }
                A::MarkDel if !repeat => {
                    self.remove_marker();
                    true
                }
                A::MarkPrev | A::MarkNext => {
                    self.jump_marker(act == A::MarkNext);
                    true
                }
                A::MarkCsv if !repeat => {
                    if let Some(p) = self.current.clone() {
                        self.export_markers(p);
                    }
                    true
                }
                A::ShotMarked | A::ShotClean | A::MarkAdd | A::MarkDel | A::MarkCsv => true,
                _ => false,
            };
            if handled {
                self.last_mouse = Instant::now();
                self.request_redraw();
                return true;
            }
        }
        match act {
            A::PrevImage | A::PrevFile => self.go(-1),
            A::NextImage | A::NextFile => self.go(1),
            A::First => {
                if let Some(i) = self.files.iter().position(|e| self.browser.passes(e, &self.marks)) {
                    self.go_to(i);
                }
            }
            A::Last => {
                if let Some(i) = self.files.iter().rposition(|e| self.browser.passes(e, &self.marks)) {
                    self.go_to(i);
                }
            }
            A::ZoomIn => self.zoom_by(WHEEL_STEP, self.center()),
            A::ZoomOut => self.zoom_by(1.0 / WHEEL_STEP, self.center()),
            A::Fit => self.reset_fit(),
            A::ActualSize => {
                if let Some(img) = self.img_size() {
                    self.zoom_anim = None;
                    self.view = View::actual_size(img, self.win(), self.center(), &self.view);
                    let k = self.video_px_ratio();
                    if k != 1.0 {
                        // 视频帧可能是缩小输出的：1:1 指原始分辨率
                        let (c, win) = (self.center(), self.win());
                        self.view.zoom_at(c, 1.0 / k, img, win);
                    }
                    self.show_zoom_badge();
                    self.request_redraw();
                }
            }
            A::Fullscreen | A::FullscreenF => self.toggle_fullscreen(),
            A::Hud => {
                self.hud_visible = !self.hud_visible;
                self.request_redraw();
            }
            A::Debug => {
                self.debug_visible = !self.debug_visible;
                self.request_redraw();
            }
            A::Drawer => self.toggle_drawer(),
            A::Undo => self.undo(),
            A::Delete => {
                if let Some(i) = self.index {
                    self.delete_at(i);
                }
            }
            A::DeleteX if self.cfg.delete_with_x => {
                if let Some(i) = self.index {
                    self.delete_at(i);
                }
            }
            A::ColorMgmt => self.toggle_color_management(),
            A::Copy => {
                if let Some(p) = self.current.clone() {
                    self.copy_image(p);
                }
            }
            A::Rename => {
                if let Some(p) = self.current.clone() {
                    self.start_rename(p);
                }
            }
            A::Settings => {
                self.settings_open = true;
                self.request_redraw();
            }
            A::ToBrowser => self.back_to_browser(),
            A::Help => {
                self.help_open = !self.help_open;
                self.request_redraw();
            }
            A::RotateCw | A::RotateCcw => self.rotate_view(act == A::RotateCw),
            A::Pick => {
                if let Some(p) = self.current.clone() {
                    self.toggle_picks(vec![p]);
                }
            }
            _ => return false,
        }
        true
    }

    fn boost_fwd_hold(&mut self) {
        let Some(h) = self.fwd_hold.as_mut() else { return };
        let Some(v) = self.video.as_ref() else {
            self.fwd_hold = None;
            return;
        };
        h.boosted = true;
        v.set_rate(3.0);
        if h.was_paused {
            v.set_paused(false);
        }
        self.video_status.rate = 3.0;
        self.video_status.paused = false;
        self.video_osd("3× ▶▶");
        self.last_mouse = Instant::now();
        self.request_redraw();
    }

    /// 松开“前进”键（或窗口失焦）。tap = true 时短按执行 +5 秒
    fn finish_fwd_hold(&mut self, tap: bool) {
        let Some(h) = self.fwd_hold.take() else { return };
        let Some(v) = self.video.as_ref() else { return };
        if h.boosted {
            v.set_rate(h.prev_rate);
            self.video_status.rate = h.prev_rate;
            if h.was_paused {
                v.set_paused(true);
                self.video_status.paused = true;
            }
            self.video_osd(crate::tf!("恢复 {0}×", fmt_rate(h.prev_rate)));
        } else if tap {
            v.seek_by(5.0, false);
            self.video_osd(crate::i18n::tr("5 秒 ▶"));
        }
        self.last_mouse = Instant::now();
        self.request_redraw();
    }

    /// 视频：显示帧与原始分辨率之比（帧按窗口大小缩小输出时 < 1）
    fn video_px_ratio(&self) -> f32 {
        let (nw, _) = self.video_status.native;
        match (self.video.is_some(), self.img_size()) {
            (true, Some(img)) if nw > 0 => img.x / nw as f32,
            _ => 1.0,
        }
    }

    /// 导出入出点之间的片段：ffmpeg -c copy，不重新编码
    fn export_clip(&mut self) {
        let Some(src) = self.current.clone() else { return };
        if self.cut_rx.is_some() {
            self.toast(crate::i18n::tr("上一个片段还在导出"));
            return;
        }
        let dur = self.video_status.duration;
        let (a, b) = match self.clip {
            (None, None) => {
                self.toast(crate::tf!("先用 {0} / {1} 设入点和出点", self.keymap.hint(crate::keymap::Act::ClipIn), self.keymap.hint(crate::keymap::Act::ClipOut)));
                return;
            }
            (a, b) => (a.unwrap_or(0.0), b.unwrap_or(dur)),
        };
        if b - a < 0.1 {
            self.toast(crate::i18n::tr("片段太短"));
            return;
        }
        let Some(ffmpeg) = crate::clip::find_ffmpeg(&self.cfg.ffmpeg_path) else {
            self.toast(crate::i18n::tr("没找到 ffmpeg.exe：在 设置 → 视频 里指定它的位置"));
            return;
        };
        let (tx, rx) = crossbeam_channel::bounded(1);
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::clip::export(&ffmpeg, &src, a, b));
            waker.wake();
        });
        self.cut_rx = Some(rx);
        self.toast(crate::tf!("正在导出片段 {0} – {1}…", crate::shot::clock(a), crate::shot::clock(b)));
    }

    /// 浏览页悬停扫帧：给鼠标下的视频取帧，先取当前段，再由近到远补齐其余段
    fn drive_scrub(&mut self) {
        if let Some((_, pv, pending)) = &mut self.scrub
            && pending.is_some()
            && let Some((_, img)) = pv.take()
        {
            let seg = pending.take().unwrap_or(0);
            let path = self.scrub.as_ref().map(|s| s.0.clone()).unwrap_or_default();
            if let Some(g) = &self.gfx {
                let ci = egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.pixels);
                let tex = g.egui_ctx.load_texture(format!("scrub-{seg}"), ci, egui::TextureOptions::LINEAR);
                self.browser.set_scrub_frame(&path, seg, tex);
                self.request_redraw();
            }
        }
        let Some((path, seg)) = self.browser.scrub_want.clone().filter(|_| self.screen == Screen::Browser) else {
            // 鼠标离开视频 / 进了看图：关掉读取器，不占着文件
            if self.scrub.as_ref().is_some_and(|s| s.2.is_none()) {
                self.scrub = None;
            }
            return;
        };
        let Some(dur) = self.browser.duration(&path) else { return };
        if self.scrub.as_ref().is_none_or(|s| s.0 != path) {
            self.scrub = Some((path.clone(), crate::video::Preview::open(path.clone(), self.waker.clone()), None));
        }
        let Some(next) = self.browser.scrub_missing(&path, seg) else { return };
        if let Some((_, pv, pending)) = &mut self.scrub
            && pending.is_none()
        {
            pv.request((next as f64 + 0.5) / crate::browser::SCRUB_SEGS as f64 * dur);
            *pending = Some(next);
        }
    }

    /// 主题或背景图设置变了：重算配色；需要时在后台加载背景图
    fn refresh_theme(&mut self) {
        let want = (self.cfg.theme_id() == crate::theme::ThemeId::Custom).then(|| self.cfg.backdrop.trim().to_string()).filter(|s| !s.is_empty());
        match &want {
            Some(p) if self.backdrop.as_ref().is_some_and(|b| b.0 == *p) => {}
            Some(p) if self.backdrop_rx.as_ref().is_some_and(|r| r.0 == *p) => {}
            Some(p) => {
                let (tx, rx) = crossbeam_channel::bounded(1);
                let waker = self.waker.clone();
                let path = p.clone();
                std::thread::spawn(move || {
                    let img = image::open(&path).ok().map(|i| {
                        // 背景只需要窗口大小，太大的图先缩小，省显存
                        let i = if i.width().max(i.height()) > 2560 { i.resize(2560, 2560, image::imageops::FilterType::Triangle) } else { i };
                        let r = i.to_rgba8();
                        crate::decode::Rgba { width: r.width(), height: r.height(), pixels: r.into_raw() }
                    });
                    if img.is_none() {
                        log::warn!("背景图读取失败：{path}");
                    }
                    let _ = tx.send(img);
                    waker.wake();
                });
                self.backdrop_rx = Some((p.clone(), rx));
            }
            None => {
                self.backdrop = None;
                self.backdrop_rx = None;
                self.browser.set_backdrop(None);
            }
        }
        self.cfg.apply_theme(self.backdrop.is_some() && want.is_some());
        if let Some(g) = &self.gfx {
            crate::theme::apply(&g.egui_ctx);
        }
        self.request_redraw();
    }

    fn poll_backdrop(&mut self) {
        let Some((path, rx)) = &self.backdrop_rx else { return };
        let Ok(img) = rx.try_recv() else { return };
        let path = path.clone();
        self.backdrop_rx = None;
        match (img, &self.gfx) {
            (Some(img), Some(g)) => {
                let ci = egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.pixels);
                let tex = g.egui_ctx.load_texture("backdrop", ci, egui::TextureOptions::LINEAR);
                self.browser.set_backdrop(Some(tex.clone()));
                self.backdrop = Some((path, tex));
            }
            _ => {
                self.toast(crate::i18n::tr("背景图片打不开，换一张试试"));
                self.backdrop = None;
                self.browser.set_backdrop(None);
            }
        }
        self.refresh_theme();
    }

    fn change_volume(&mut self, d: f64) {
        let Some(v) = self.video.as_ref() else { return };
        let base = if self.video_status.muted { 0.0 } else { self.video_status.volume };
        let nv = ((base + d) * 100.0).round() / 100.0;
        let nv = nv.clamp(0.0, 1.0);
        v.set_volume(nv);
        if self.video_status.muted && nv > 0.0 {
            v.set_muted(false);
        }
        self.video_status.volume = nv;
        self.video_status.muted = false;
        self.cfg.video_volume = nv;
        self.cfg.video_muted = false;
        self.video_osd(crate::tf!("音量 {0:.0}%", nv * 100.0));
    }

    /// 控制条透明度：暂停 / 刚动过鼠标 / 悬停时显示，否则 2 秒后淡出
    fn video_bar_alpha(&self, now: Instant) -> f32 {
        if self.video.is_none() || self.error.is_some() || self.screen != Screen::Viewer {
            return 0.0;
        }
        let st = &self.video_status;
        if st.paused || st.ended || !st.loaded || self.video_bar_engaged {
            return 1.0;
        }
        let idle = now.saturating_duration_since(self.last_mouse).as_secs_f32();
        (1.0 - (idle - 2.0) / 0.3).clamp(0.0, 1.0)
    }

    /// 关闭按钮 / 翻页箭头的透明度：鼠标动过就显示，静止 2 秒淡出
    fn nav_alpha(&self, now: Instant) -> f32 {
        if !self.cfg.nav_buttons
            || self.screen != Screen::Viewer
            || self.modal_open()
            || self.cursor_hidden
            || self.hold.is_some()
            || self.panning.is_some()
            || self.current.is_none()
        {
            return 0.0;
        }
        crate::navui::alpha(now.saturating_duration_since(self.last_mouse).as_secs_f32(), self.nav_hover)
    }

    /// 小图 / 小视频放大显示时用双三次插值
    fn smooth_upscale(&self) -> bool {
        let Some(img) = self.img_size() else { return false };
        self.cfg.upscale_max != 1.0 && self.view.scale > 1.0 && fit_scale(img, self.win()) > 1.0001 && (self.view.mode == Mode::Fit || self.view.scale < 6.0)
    }

    fn set_current(&mut self, path: PathBuf, size: Option<u64>) {
        self.remember_video_pos();
        self.video = None;
        self.video_preview = None;
        self.preview_tex = None;
        self.preview_want = None;
        self.seek_since = None;
        self.video_frame = None;
        self.video_press = None;
        self.video_status = Default::default();
        if crate::video::is_video_path(&path) && self.screen == Screen::Viewer {
            self.video = Some(crate::video::Player::open(
                path.clone(),
                self.waker.clone(),
                self.cfg.video_volume,
                self.cfg.video_muted,
                self.cfg.video_loop,
            ));
            self.last_mouse = Instant::now(); // 刚打开时先亮出控制条
        }
        self.current_size = size; // 不知道时等解码结果 / 文件夹扫描补上，界面线程不去查磁盘
        self.current = Some(path);
        self.loading_since = Instant::now();
        self.error = None;
        self.hold = None;
        self.panning = None;
        self.zoom_anim = None;
        self.play = None;
        self.meta = None;
        self.refocus_loader();
        self.poll_current();
        self.poll_compare();
        self.ensure_meta();
    }

    // ───────────────────────── Metadata ─────────────────────────

    /// 抽屉打开时，为当前图后台读取 Metadata（需等图片解码完以拿到 ICC / 分辨率）
    fn ensure_meta(&mut self) {
        if !self.drawer_open {
            return;
        }
        let Some(cur) = self.current.clone() else { return };
        if self.meta.as_ref().is_some_and(|m| m.path == cur) || self.meta_rx.as_ref().is_some_and(|(p, _)| *p == cur) {
            return;
        }
        let shown = self.shown.clone().filter(|s| {
            !s.provisional && self.gfx.as_ref().and_then(|g| g.images.current_path()).is_some_and(|p| *p == cur)
        });
        if shown.is_none() && self.error.is_none() {
            return; // 等解码完成后再读
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        let waker = self.waker.clone();
        let path = cur.clone();
        std::thread::spawn(move || {
            let m = crate::meta::read(&path, shown.as_deref());
            let _ = tx.send(m);
            waker.wake();
        });
        self.meta_rx = Some((cur, rx));
    }

    fn toggle_drawer(&mut self) {
        self.drawer_open = !self.drawer_open;
        self.drawer_by_hover = false;
        self.refit_or_clamp();
        self.ensure_meta();
        self.request_redraw();
    }

    // ───────────────────────── 文件操作 ─────────────────────────

    fn resync_index(&mut self) {
        self.index = self.current.as_ref().and_then(|c| self.files.iter().position(|e| &e.path == c));
    }

    /// 从列表移除第 i 项。看图模式显示下一张（末尾则上一张）；浏览模式选中下一项
    fn remove_at(&mut self, i: usize) {
        if i >= self.files.len() {
            return;
        }
        let e = self.files.remove(i);
        self.files_gen += 1;
        self.loader.forget(&e.path);
        self.browser.forget_thumb(&e.path);
        let next = (!self.files.is_empty()).then(|| i.min(self.files.len() - 1));
        self.browser.multi.remove(&e.path);
        self.browser.sel_ver += 1;
        if let Some(c) = self.compare.as_mut() {
            c.remove_path(&e.path);
        }
        if self.screen != Screen::Viewer {
            if self.browser.selected.as_ref() == Some(&e.path) {
                self.browser.selected = next.map(|j| self.files[j].path.clone());
            }
            if self.current.as_ref() == Some(&e.path) {
                self.current = None;
            }
            self.resync_index();
            self.request_redraw();
            return;
        }
        let Some(j) = next else {
            self.index = None;
            self.current = None;
            self.shown = None;
            self.meta = None;
            if let Some(g) = self.gfx.as_mut() {
                g.images.clear();
            }
            self.request_redraw();
            return;
        };
        self.index = Some(j);
        let e = self.files[j].clone();
        self.set_current(e.path, Some(e.size));
        self.request_redraw();
    }

    fn reinsert(&mut self, entry: FileEntry, index: usize) {
        if entry.path.parent() != self.dir.as_deref() {
            return; // 已经离开那个文件夹：文件已恢复，只是不在当前列表里
        }
        let i = index.min(self.files.len());
        self.files.insert(i, entry.clone());
        self.files_gen += 1;
        if self.screen == Screen::Compare {
            if let Some(c) = self.compare.as_mut()
                && c.cells.len() < 4
                && !c.cells.contains(&entry.path)
            {
                c.cells.push(entry.path);
            }
            self.resync_index();
            self.cmp_focus();
        } else if self.screen == Screen::Browser {
            self.browser.reveal(Some(entry.path));
            self.resync_index();
        } else {
            self.index = Some(i);
            self.set_current(entry.path, Some(entry.size));
        }
        self.request_redraw();
    }

    fn delete_at(&mut self, i: usize) {
        let Some(e) = self.files.get(i).cloned() else { return };
        self.release_file(&e.path);
        self.ops.submit(Action::Trashed { entry: e, index: i });
        self.remove_at(i);
        self.toast(crate::i18n::tr("已移入回收站 · Ctrl+Z 撤销"));
    }

    fn file_to_slot(&mut self, i: usize, slot: usize, copy: bool) {
        let Some(e) = self.files.get(i).cloned() else { return };
        if !copy {
            self.release_file(&e.path);
        }
        let Some(dir) = self.cfg.slot(slot).or_else(|| self.pick_slot(slot)) else {
            self.toast(crate::tf!("归类目录 {0} 未设置（Ctrl+{0} 设置）", slot + 1));
            return;
        };
        if !dir.is_dir() {
            self.toast(crate::tf!("目录不存在：{0}", dir.display()));
            return;
        }
        if e.path.parent() == Some(dir.as_path()) {
            self.toast(crate::i18n::tr("已经在该目录中"));
            return;
        }
        let Some(name) = e.path.file_name() else { return };
        let to = crate::ops::unique_dest(&dir, name);
        let dir_name = crate::browser::display_name(&dir);
        if copy {
            // 复制在后台线程做（大视频复制可能要好几秒）
            self.ops.submit(Action::CopyFile { from: e.path.clone(), to });
            self.toast(crate::tf!("已复制到 {0}", dir_name));
        } else {
            self.marks.rename(&e.path, &to);
            self.history.rename(&e.path, &to);
            self.ops.submit(Action::Moved { entry: e, index: i, to });
            self.remove_at(i);
            self.toast(crate::tf!("已移至 {0}", dir_name));
        }
    }

    // ───────────────────────── 多选批量操作 / 精选 / 对比 ─────────────────────────

    /// 一组路径在 files 里的下标（找不到的忽略），从大到小
    fn indices_desc(&self, paths: &[PathBuf]) -> Vec<usize> {
        let set: std::collections::HashSet<&PathBuf> = paths.iter().collect();
        let mut v: Vec<usize> = self.files.iter().enumerate().filter(|(_, e)| set.contains(&e.path)).map(|(i, _)| i).collect();
        v.sort_unstable_by(|a, b| b.cmp(a));
        v
    }

    fn batch_delete(&mut self, paths: Vec<PathBuf>) {
        let idx = self.indices_desc(&paths);
        if idx.len() <= 1 {
            if let Some(&i) = idx.first() {
                self.delete_at(i);
            }
            return;
        }
        let mut group = Vec::new();
        for i in idx {
            let e = self.files[i].clone();
            self.release_file(&e.path);
            group.push(Action::Trashed { entry: e, index: i });
            self.remove_at(i);
        }
        let n = group.len();
        self.ops.submit(Action::Group(group));
        self.browser.multi.clear();
        self.browser.sel_ver += 1;
        self.toast(crate::tf!("已将 {0} 项移入回收站 · Ctrl+Z 撤销", n));
    }

    fn batch_slot(&mut self, paths: Vec<PathBuf>, slot: usize, copy: bool) {
        let idx = self.indices_desc(&paths);
        if idx.len() <= 1 {
            if let Some(&i) = idx.first() {
                self.file_to_slot(i, slot, copy);
            }
            return;
        }
        let Some(dir) = self.cfg.slot(slot).or_else(|| self.pick_slot(slot)) else {
            self.toast(crate::tf!("归类目录 {0} 未设置（Ctrl+{0} 设置）", slot + 1));
            return;
        };
        if !dir.is_dir() {
            self.toast(crate::tf!("目录不存在：{0}", dir.display()));
            return;
        }
        if self.dir.as_deref() == Some(dir.as_path()) {
            self.toast(crate::i18n::tr("已经在该目录中"));
            return;
        }
        let mut group = Vec::new();
        let mut taken = std::collections::HashSet::new();
        for i in idx {
            let e = self.files[i].clone();
            let Some(name) = e.path.file_name() else { continue };
            let mut to = crate::ops::unique_dest(&dir, name);
            // 同一批里也不能撞名
            let mut k = 1;
            while taken.contains(&to) {
                to = dir.join(format!("{} ({k})", name.to_string_lossy()));
                k += 1;
            }
            taken.insert(to.clone());
            if copy {
                group.push(Action::CopyFile { from: e.path.clone(), to });
            } else {
                self.release_file(&e.path);
                self.marks.rename(&e.path, &to);
                self.history.rename(&e.path, &to);
                group.push(Action::Moved { entry: e, index: i, to });
                self.remove_at(i);
            }
        }
        let n = group.len();
        self.ops.submit(Action::Group(group));
        let dn = crate::browser::display_name(&dir);
        if !copy {
            self.browser.multi.clear();
            self.browser.sel_ver += 1;
        self.browser.sel_ver += 1;
        }
        self.toast(if copy { crate::tf!("已复制 {0} 项到 {1} · Ctrl+Z 撤销", n, dn) } else { crate::tf!("已移动 {0} 项到 {1} · Ctrl+Z 撤销", n, dn) });
    }

    fn toggle_picks(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let on = self.marks.toggle_picks(&paths);
        let n = paths.len();
        self.toast(match (on, n) {
            (true, 1) => crate::i18n::tr("已精选").to_string(),
            (false, 1) => crate::i18n::tr("已取消精选").to_string(),
            (true, n) => crate::tf!("已精选 {0} 项", n),
            (false, n) => crate::tf!("已取消 {0} 项精选", n),
        });
        self.request_redraw();
    }

    fn copy_files(&mut self, paths: Vec<PathBuf>) {
        match crate::shell::copy_files(&paths) {
            Ok(()) => self.toast(if paths.len() == 1 { crate::i18n::tr("已复制文件，可在资源管理器或聊天软件里粘贴").into() } else { crate::tf!("已复制 {0} 个文件", paths.len()) }),
            Err(e) => self.toast(e),
        }
    }

    fn hwnd(&self) -> Option<isize> {
        self.gfx.as_ref().and_then(|g| {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            match g.window.window_handle().ok()?.as_raw() {
                RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
                _ => None,
            }
        })
    }

    fn drag_out(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let hwnd = self.hwnd();
        // 按住 Shift 开始拖 = 移动；默认复制，防止误拖走
        let allow_move = self.mods.shift_key() || crate::shell::mods().1;
        for p in &paths {
            // 正在播放 / 扫帧的视频先放开，接收方才能读
            if self.scrub.as_ref().is_some_and(|s| &s.0 == p)
                && let Some((_, pv, _)) = self.scrub.take()
            {
                pv.close_wait();
            }
        }
        log::info!("拖出 {} 个文件（移动={}）", paths.len(), allow_move);
        if allow_move {
            for p in &paths {
                self.release_file(p);
            }
        }
        self.own_drag = Some((paths.iter().cloned().collect(), Instant::now()));
        let r = crate::shell::drag_out(hwnd, &paths, allow_move);
        // 松开鼠标被系统拖放循环收走了：补一个给界面
        self.inject_release = true;
        // 松手在自己窗口里：交给拖入处理（移到子文件夹），不提示“已拖出”
        let inside = crate::shell::cursor_in(hwnd).is_some_and(|(x, y)| {
            let w = self.gfx.as_ref().map(|g| g.window.inner_size()).unwrap_or_default();
            x >= 0.0 && y >= 0.0 && x < w.width as f32 && y < w.height as f32
        });
        if allow_move && !inside {
            self.rescan();
        }
        match r {
            Ok(_) if inside => {}
            Ok(true) => self.toast(if paths.len() == 1 { crate::i18n::tr("已拖出").into() } else { crate::tf!("已拖出 {0} 个文件", paths.len()) }),
            Ok(false) => {}
            Err(e) => self.toast(e),
        }
        self.request_redraw();
    }

    // ───────────────────────── 资源管理器式操作：拖入 / 粘贴 / 新建 / 刷新 ─────────────────────────

    /// 静默重扫当前文件夹（列表、选中项、滚动位置保持不变）
    fn rescan(&mut self) {
        if let Some(d) = self.dir.clone() {
            self.quiet_rescan = true;
            self.start_scan(d);
        }
    }

    /// 拖入悬停：把鼠标位置和按键交给浏览页画提示
    fn update_drop_view(&mut self) {
        let Some(files) = &self.drop_hover else { return };
        let ppp = self.gfx.as_ref().map_or(1.0, |g| g.window.scale_factor() as f32);
        let pos = crate::shell::cursor_in(self.hwnd()).map(|(x, y)| egui::pos2(x / ppp, y / ppp));
        let (c, s) = crate::shell::mods();
        let v = crate::browser::DropView { pos, n: files.len(), ctrl: c, shift: s };
        let changed = self.browser.drop.as_ref().is_none_or(|o| o.pos != v.pos || o.ctrl != v.ctrl || o.shift != v.shift || o.n != v.n);
        if changed && self.screen == Screen::Browser {
            self.browser.drop = Some(v);
            self.request_redraw();
        }
    }

    fn handle_drop(&mut self) {
        let paths = std::mem::take(&mut self.pending_drop);
        let (pos, (ctrl, shift)) = self.drop_at;
        let internal = self.own_drag.take().is_some_and(|(set, t)| t.elapsed() < Duration::from_secs(5) && paths.iter().all(|p| set.contains(p)));
        log::info!("拖入 {} 项（内部={internal}，Ctrl={ctrl}，Shift={shift}）", paths.len());
        if self.screen != Screen::Browser || self.dir.is_none() {
            if !internal && let Some(p) = paths.into_iter().next() {
                self.open_path(p);
            }
            return;
        }
        let ppp = self.gfx.as_ref().map_or(1.0, |g| g.window.scale_factor() as f32);
        let pt = pos.map(|(x, y)| egui::pos2(x / ppp, y / ppp));
        match self.browser.drop_target(pt, self.dir.as_deref()) {
            crate::browser::DropTarget::Open => {
                if !internal && let Some(p) = paths.into_iter().next() {
                    self.open_path(p);
                }
            }
            crate::browser::DropTarget::Into(dest) => {
                // 和资源管理器一样：自己窗口里拖 = 移动（Ctrl 复制）；从外面拖进来 = 复制（Shift 移动）
                let mv = if internal { !ctrl } else { shift && !ctrl };
                let srcs: Vec<PathBuf> = paths.into_iter().filter(|p| *p != dest && !dest.starts_with(p) && (p.parent() != Some(dest.as_path()) || (ctrl && !mv))).collect();
                if srcs.is_empty() {
                    if !internal {
                        self.toast(crate::i18n::tr("已经在这个文件夹里"));
                    }
                    return;
                }
                let all_listed = srcs.iter().all(|p| self.files.iter().any(|e| &e.path == p));
                if internal && all_listed {
                    // 当前文件夹里的文件移到 / 复制到子文件夹：走自己的撤销栈
                    self.move_to_dir(srcs, dest, !mv);
                } else {
                    if mv {
                        for p in &srcs {
                            self.release_file(p);
                        }
                    }
                    self.start_file_op(if mv { crate::shell::OpKind::Move } else { crate::shell::OpKind::Copy }, srcs, Some(dest));
                }
            }
        }
    }

    /// 系统复制 / 移动 / 删除（后台线程；进度框、重名询问由系统负责）
    fn start_file_op(&mut self, kind: crate::shell::OpKind, srcs: Vec<PathBuf>, dest: Option<PathBuf>) {
        let hwnd = self.hwnd();
        let tx = self.fop_tx.clone();
        let waker = self.waker.clone();
        let n = srcs.len();
        std::thread::Builder::new()
            .name("shell-file-op".into())
            .spawn(move || {
                let result = crate::shell::file_op(hwnd, kind, &srcs, dest.as_deref());
                let _ = tx.send(FileOpDone { kind, n, dest, result });
                waker.wake();
            })
            .ok();
        if kind != crate::shell::OpKind::Delete {
            self.toast(crate::tf!("正在处理 {0} 项…", n));
        }
    }

    fn on_file_op(&mut self, d: FileOpDone) {
        use crate::shell::OpKind;
        match d.result {
            Ok(true) => {
                let name = d.dest.as_deref().map(crate::browser::display_name).unwrap_or_default();
                self.toast(match d.kind {
                    OpKind::Copy => crate::tf!("已复制 {0} 项到「{1}」", d.n, name),
                    OpKind::Move => crate::tf!("已移动 {0} 项到「{1}」", d.n, name),
                    OpKind::Delete => crate::i18n::tr("已删除到回收站").to_string(),
                });
            }
            Ok(false) => self.toast(crate::i18n::tr("已取消")),
            Err(e) => self.toast(crate::tf!("操作失败：{0}", e)),
        }
        if self.screen == Screen::Browser {
            self.rescan();
        }
        self.browser.forget_tree();
    }

    /// 当前文件夹里的一组文件移到 / 复制到另一个文件夹（可 Ctrl+Z 撤销）
    fn move_to_dir(&mut self, paths: Vec<PathBuf>, dir: PathBuf, copy: bool) {
        let idx = self.indices_desc(&paths);
        if idx.is_empty() {
            return;
        }
        let mut group = Vec::new();
        let mut taken = std::collections::HashSet::new();
        for i in idx {
            let e = self.files[i].clone();
            let Some(name) = e.path.file_name() else { continue };
            let mut to = crate::ops::unique_dest(&dir, name);
            let mut k = 1;
            while taken.contains(&to) {
                to = dir.join(format!("{} ({k})", name.to_string_lossy()));
                k += 1;
            }
            taken.insert(to.clone());
            if copy {
                group.push(Action::CopyFile { from: e.path.clone(), to });
            } else {
                self.release_file(&e.path);
                self.marks.rename(&e.path, &to);
                self.history.rename(&e.path, &to);
                group.push(Action::Moved { entry: e, index: i, to });
                self.remove_at(i);
            }
        }
        let n = group.len();
        self.ops.submit(if n == 1 { group.pop().unwrap_or(Action::Group(Vec::new())) } else { Action::Group(group) });
        if !copy {
            self.browser.multi.clear();
            self.browser.sel_ver += 1;
        }
        let dn = crate::browser::display_name(&dir);
        self.toast(if copy { crate::tf!("已复制 {0} 项到 {1} · Ctrl+Z 撤销", n, dn) } else { crate::tf!("已移动 {0} 项到 {1} · Ctrl+Z 撤销", n, dn) });
    }

    fn cut_files(&mut self, paths: Vec<PathBuf>) {
        match crate::shell::cut_files(&paths) {
            Ok(()) => self.toast(crate::tf!("已剪切 {0} 项 · 到目标文件夹粘贴", paths.len())),
            Err(e) => self.toast(e),
        }
    }

    /// Ctrl+V：剪贴板里是文件 → 复制 / 移动进当前文件夹；是图片 → 存成 PNG
    fn paste(&mut self) {
        let Some(dir) = self.dir.clone() else { return };
        if let Some((files, cut)) = crate::shell::clipboard_files()
            && !files.is_empty()
        {
            if cut {
                for p in &files {
                    self.release_file(p);
                }
            }
            self.start_file_op(if cut { crate::shell::OpKind::Move } else { crate::shell::OpKind::Copy }, files, Some(dir));
            return;
        }
        let img = arboard::Clipboard::new().and_then(|mut c| c.get_image());
        let Ok(img) = img else {
            self.toast(crate::i18n::tr("剪贴板里没有文件或图片"));
            return;
        };
        let (tx, rx) = crossbeam_channel::bounded(1);
        let waker = self.waker.clone();
        let name = format!("{} {}.png", crate::i18n::tr("粘贴的图片"), chrono::Local::now().format("%Y-%m-%d %H%M%S"));
        let to = crate::ops::unique_dest(&dir, std::ffi::OsStr::new(&name));
        let (w, h, bytes) = (img.width as u32, img.height as u32, img.bytes.into_owned());
        std::thread::spawn(move || {
            let r = (|| -> Result<String, String> {
                let f = std::fs::File::create(&to).map_err(|e| e.to_string())?;
                let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                let mut wr = enc.write_header().map_err(|e| e.to_string())?;
                wr.write_image_data(&bytes).map_err(|e| e.to_string())?;
                Ok(crate::tf!("已粘贴为 {0}", crate::browser::display_name(&to)))
            })();
            let _ = tx.send(r.map_err(|e| crate::tf!("粘贴失败：{0}", e)));
            waker.wake();
        });
        self.clip_rx = Some(rx);
        self.quiet_rescan = true;
        // 写完后刷新：写盘很快，稍后的重扫由 clip 结果触发
        self.paste_rescan = true;
    }

    /// Ctrl+Shift+N：建“新建文件夹”，然后直接重命名
    fn new_folder(&mut self) {
        let Some(dir) = self.dir.clone() else { return };
        let base = crate::i18n::tr("新建文件夹");
        let mut p = dir.join(base);
        let mut k = 2;
        while p.exists() {
            p = dir.join(format!("{base} ({k})"));
            k += 1;
        }
        match std::fs::create_dir(&p) {
            Ok(()) => {
                self.rename_after_scan = Some(p);
                self.rescan();
            }
            Err(e) => self.toast(crate::tf!("新建文件夹失败：{0}", e)),
        }
    }

    /// 测试用：SV_TEST_DROP 指向的文件出现时，按里面的内容模拟拖入
    /// 第一行 "x y [ctrl] [shift] [hover]"（物理像素），后面每行一个路径
    fn test_drop_hook(&mut self) {
        let Some(f) = std::env::var_os("SV_TEST_DROP") else { return };
        let Ok(text) = std::fs::read_to_string(&f) else { return };
        let _ = std::fs::remove_file(&f);
        let mut lines = text.lines();
        let head: Vec<&str> = lines.next().unwrap_or_default().split_whitespace().collect();
        let x = head.first().and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let y = head.get(1).and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let paths: Vec<PathBuf> = lines.filter(|l| !l.trim().is_empty()).map(PathBuf::from).collect();
        if head.contains(&"hover") {
            let ppp = self.gfx.as_ref().map_or(1.0, |g| g.window.scale_factor() as f32);
            self.browser.drop = Some(crate::browser::DropView { pos: Some(egui::pos2(x / ppp, y / ppp)), n: paths.len(), ctrl: head.contains(&"ctrl"), shift: head.contains(&"shift") });
            self.request_redraw();
            return;
        }
        self.browser.drop = None;
        if head.contains(&"internal") {
            self.own_drag = Some((paths.iter().cloned().collect(), Instant::now()));
        }
        self.drop_at = (Some((x, y)), (head.contains(&"ctrl"), head.contains(&"shift")));
        self.pending_drop = paths;
        self.handle_drop();
        self.request_redraw();
    }

    fn enter_compare(&mut self, paths: Vec<PathBuf>) {
        let imgs: Vec<PathBuf> = paths.into_iter().filter(|p| !crate::video::is_video_path(p) && self.files.iter().any(|e| &e.path == p)).collect();
        if imgs.len() < 2 {
            self.toast(crate::i18n::tr("先选 2~4 张图片（Ctrl+单击多选），再按 C 对比"));
            return;
        }
        if imgs.len() > 4 {
            self.toast(crate::tf!("一次最多对比 4 张（已选 {0} 张）", imgs.len()));
            return;
        }
        self.compare = Some(crate::compare::Compare::new(imgs));
        self.screen = Screen::Compare;
        self.swallow_keys = true;
        self.cmp_back = false;
        self.thumbs.want(Vec::new());
        self.cmp_focus();
        self.poll_compare(); // 已在内存缓存里的图不会再触发唤醒，直接上传
        self.request_redraw();
    }

    fn cmp_focus(&self) {
        if let Some(c) = &self.compare
            && let Some(first) = c.cells.first()
        {
            self.loader.focus(first, &c.cells[1..]);
        }
    }

    fn exit_compare(&mut self) {
        let Some(c) = self.compare.take() else { return };
        self.cmp_back = false;
        self.screen = Screen::Browser;
        self.swallow_keys = true;
        // 回到浏览页时保留这几张的选择，方便接着操作
        self.browser.multi = c.cells.iter().cloned().collect();
        self.browser.sel_ver += 1;
        if let Some(p) = c.cells.get(c.sel) {
            self.browser.reveal(Some(p.clone()));
        }
        self.browser.resend_wants();
        if let Some(g) = self.gfx.as_mut() {
            for r in &mut g.cmp {
                r.clear();
            }
        }
        self.request_redraw();
    }

    /// 解码好的图上传到各格的渲染器
    fn poll_compare(&mut self) {
        let (Some(c), Some(g)) = (self.compare.as_ref(), self.gfx.as_mut()) else { return };
        while g.cmp.len() < c.cells.len() {
            let r = g.images.share(&g.gpu.device);
            g.cmp.push(r);
        }
        let mut changed = false;
        // 每次最多上传一格（一张大图上传要几十毫秒），其余下一帧接着传，进对比时界面不卡
        let mut uploaded = false;
        for (i, p) in c.cells.iter().enumerate() {
            if uploaded {
                changed = true;
                break;
            }
            let r = &mut g.cmp[i];
            let showing_preview = r.image.as_ref().is_some_and(|im| im.path == *p && im.is_provisional());
            if r.current_path() == Some(p) && !showing_preview {
                continue;
            }
            match self.loader.get(p) {
                Some(Slot::Preview(_)) if r.current_path() == Some(p) => {}
                Some(Slot::Ready(img) | Slot::Preview(img)) => {
                    r.set_image(&g.gpu.device, &g.gpu.queue, p.clone(), img, None);
                    changed = true;
                    uploaded = true;
                }
                Some(Slot::Failed(_)) if r.current_path().is_some() => {
                    r.clear();
                    changed = true;
                }
                Some(Slot::Failed(_)) | None => {}
            }
        }
        if changed {
            g.window.request_redraw();
        }
    }

    fn on_compare(&mut self, outs: Vec<crate::compare::Out>) {
        use crate::compare::Out;
        for o in outs {
            let path = |s: &Self, i: usize| s.compare.as_ref().and_then(|c| c.cells.get(i).cloned());
            match o {
                Out::Exit => self.exit_compare(),
                Out::Open(i) => {
                    if let Some(p) = path(self, i)
                        && let Some(k) = self.files.iter().position(|e| e.path == p)
                    {
                        self.open_index(k);
                        self.cmp_back = true;
                    }
                }
                Out::Trash(i) => {
                    if let Some(p) = path(self, i) {
                        self.batch_delete(vec![p]);
                    }
                }
                Out::Remove(i) => {
                    if let Some(c) = self.compare.as_mut() {
                        c.remove(i);
                        if c.cells.is_empty() {
                            self.exit_compare();
                        }
                    }
                }
                Out::Pick(i) => {
                    if let Some(p) = path(self, i) {
                        self.toggle_picks(vec![p]);
                    }
                }
                Out::Undo => self.undo(),
                Out::DragWindow => self.drag_window(),
                Out::ToggleMax => {
                    if let Some(g) = &self.gfx {
                        g.window.set_maximized(!g.window.is_maximized());
                    }
                }
                Out::Minimize => {
                    if let Some(g) = &self.gfx {
                        g.window.set_minimized(true);
                    }
                }
                Out::Close => self.exit_requested = true,
            }
        }
        if self.compare.as_ref().is_some_and(|c| c.cells.is_empty()) {
            self.exit_compare();
        }
        self.request_redraw();
    }

    /// 弹出文件夹选择框绑定归类目录（仅 Windows）
    fn pick_slot(&mut self, slot: usize) -> Option<PathBuf> {
        #[cfg(windows)]
        {
            let start = self.dir.clone();
            let mut dlg = rfd::FileDialog::new().set_title(crate::tf!("选择归类目录 {0}", slot + 1));
            if let Some(s) = start {
                dlg = dlg.set_directory(s);
            }
            let dir = dlg.pick_folder()?;
            self.cfg.slots[slot] = dir.display().to_string();
            self.cfg.save();
            Some(dir)
        }
        #[cfg(not(windows))]
        {
            let _ = slot;
            None
        }
    }

    fn slot_names(&self) -> [Option<String>; 9] {
        std::array::from_fn(|i| self.cfg.slot(i).map(|p| format!("{}  ·  {}", crate::browser::display_name(&p), p.display())))
    }

    fn undo(&mut self) {
        let Some(a) = self.ops.undo_last() else {
            self.toast(crate::i18n::tr("没有可撤销的操作"));
            return;
        };
        match a {
            Action::Trashed { entry, index } => {
                self.toast(crate::i18n::tr("已从回收站恢复"));
                self.pending_restore = vec![(entry, index)];
            }
            Action::Moved { entry, index, to } => {
                self.toast(crate::i18n::tr("已撤销移动"));
                self.marks.rename(&to, &entry.path);
                self.history.rename(&to, &entry.path);
                self.pending_restore = vec![(entry, index)];
            }
            Action::CopyFile { .. } => self.toast(crate::i18n::tr("已撤销复制")),
            Action::Group(v) => {
                self.toast(crate::tf!("已撤销 {0} 项", v.len()));
                self.pending_restore = v
                    .into_iter()
                    .filter_map(|a| match a {
                        Action::Trashed { entry, index } => Some((entry, index)),
                        Action::Moved { entry, index, to } => {
                            self.marks.rename(&to, &entry.path);
                            self.history.rename(&to, &entry.path);
                            Some((entry, index))
                        }
                        _ => None,
                    })
                    .collect();
            }
            Action::Renamed { from, to } => {
                self.apply_rename(&to, &from);
                self.toast(crate::i18n::tr("已撤销重命名"));
            }
        }
    }

    fn on_op_outcome(&mut self, out: Outcome) {
        match out {
            Outcome::Done => {}
            Outcome::Undone => {
                // 文件已回到原位，再按原顺序插回列表
                let mut v = std::mem::take(&mut self.pending_restore);
                v.sort_by_key(|x| x.1);
                for (e, i) in v {
                    self.reinsert(e, i);
                }
            }
            Outcome::Failed { action, undo, error } => {
                // 整组撤销部分失败：已经回来的文件照样插回
                let mut back = std::mem::take(&mut self.pending_restore);
                back.retain(|(e, _)| e.path.exists());
                back.sort_by_key(|x| x.1);
                if undo {
                    for (e, i) in back {
                        self.reinsert(e, i);
                    }
                }
                self.toast(error);
                if !undo {
                    // 执行失败：回滚列表
                    self.ops.forget(&action);
                    let mut v: Vec<(FileEntry, usize)> = match action {
                        Action::Trashed { entry, index } | Action::Moved { entry, index, .. } => vec![(entry, index)],
                        Action::Group(v) => v
                            .into_iter()
                            .filter_map(|a| match a {
                                Action::Trashed { entry, index } | Action::Moved { entry, index, .. } => Some((entry, index)),
                                _ => None,
                            })
                            .collect(),
                        Action::CopyFile { .. } | Action::Renamed { .. } => Vec::new(),
                    };
                    v.sort_by_key(|x| x.1);
                    for (e, i) in v {
                        self.reinsert(e, i);
                    }
                } else if let Action::Renamed { from, to } = action {
                    self.apply_rename(&from, &to);
                }
            }
        }
    }

    // ───────────────────────── 重命名 / 复制 / 菜单 ─────────────────────────

    fn start_rename(&mut self, path: PathBuf) {
        let text = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        self.rename = Some(RenameState { path, text, first: true, error: None });
        self.request_redraw();
    }

    fn commit_rename(&mut self, name: String) {
        let Some(st) = self.rename.as_mut() else { return };
        let from = st.path.clone();
        let bad = name.is_empty() || name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) || name.ends_with(['.', ' ']);
        if bad {
            st.error = Some(crate::i18n::tr("文件名不能为空，也不能包含 \\ / : * ? \" < > |").into());
            return;
        }
        let Some(parent) = from.parent() else { return };
        let to = parent.join(&name);
        if to == from {
            self.rename = None;
            return;
        }
        let case_only = to.to_string_lossy().to_lowercase() == from.to_string_lossy().to_lowercase();
        if to.exists() && !case_only {
            st.error = Some(if from.is_dir() { crate::i18n::tr("已存在同名文件夹").into() } else { crate::i18n::tr("已存在同名文件").into() });
            return;
        }
        let was_playing = self.video.as_ref().is_some_and(|v| v.path == from);
        self.release_file(&from);
        if let Err(e) = std::fs::rename(&from, &to) {
            if let Some(st) = self.rename.as_mut() {
                st.error = Some(crate::tf!("重命名失败：{0}", e));
            }
            if was_playing {
                self.current = None;
                if let Some(i) = self.index.take() {
                    self.go_to(i);
                }
            }
            return;
        }
        self.rename = None;
        self.apply_rename(&from, &to);
        if was_playing && self.screen == Screen::Viewer {
            // 视频改名后从头重新打开
            self.current = None;
            if let Some(i) = self.index.take() {
                self.go_to(i);
            }
        }
        self.ops.undo.push(Action::Renamed { from, to });
        self.toast(crate::i18n::tr("已重命名 · Ctrl+Z 撤销"));
    }

    /// 把列表、当前图、选中项里的 from 换成 to
    fn apply_rename(&mut self, from: &Path, to: &Path) {
        let name: Box<str> = to.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().into();
        for e in self.files.iter_mut().filter(|e| e.path == from) {
            e.path = to.to_path_buf();
            e.name = name.clone();
        }
        for d in self.dirs.iter_mut().filter(|d| d.path == from) {
            d.path = to.to_path_buf();
            d.name = name.clone();
        }
        self.files_gen += 1;
        self.marks.rename(from, to);
        self.history.rename(from, to);
        self.loader.forget(from);
        self.browser.forget_thumb(from);
        if self.current.as_deref() == Some(from) {
            self.current = Some(to.to_path_buf());
            self.meta = None;
            if let Some(g) = self.gfx.as_mut() {
                g.images.rename_current(from, to.to_path_buf());
            }
            self.refocus_loader();
        }
        if self.browser.selected.as_deref() == Some(from) {
            self.browser.selected = Some(to.to_path_buf());
        }
        self.request_redraw();
    }

    /// 复制图片到剪贴板（后台线程，大图不卡界面）
    fn copy_image(&mut self, path: PathBuf) {
        if crate::video::is_video_path(&path) {
            let Some(f) = self.video_frame.clone().filter(|_| self.current.as_ref() == Some(&path)) else {
                self.toast(crate::i18n::tr("先打开视频，再复制当前画面"));
                return;
            };
            let (tx, rx) = crossbeam_channel::bounded(1);
            let waker = self.waker.clone();
            std::thread::spawn(move || {
                let r = arboard::Clipboard::new()
                    .map_err(|e| crate::tf!("剪贴板不可用：{0}", e))
                    .and_then(|mut cb| {
                        cb.set_image(arboard::ImageData { width: f.width as usize, height: f.height as usize, bytes: std::borrow::Cow::Borrowed(&f.pixels) })
                            .map_err(|e| crate::tf!("复制失败：{0}", e))
                    })
                    .map(|_| crate::i18n::tr("已复制当前画面").to_string());
                let _ = tx.send(r);
                waker.wake();
            });
            self.clip_rx = Some(rx);
            return;
        }
        let ready = match self.loader.get(&path) {
            Some(Slot::Ready(img)) => Some(img),
            _ => None,
        };
        let color = self.color.clone();
        let (tx, rx) = crossbeam_channel::bounded(1);
        let waker = self.waker.clone();
        if ready.is_none() {
            self.toast(crate::i18n::tr("正在复制…"));
        }
        std::thread::spawn(move || {
            let r = (|| -> Result<String, String> {
                let img = match ready {
                    Some(i) => i,
                    None => Arc::new(crate::decode::decode_file(&path, &color)?),
                };
                // 超过 1 亿像素的图复制 4096 预览，避免剪贴板几 GB
                let (src, note) = match &img.preview {
                    Some(p) if (img.full.width as u64 * img.full.height as u64) > 100_000_000 => (p, crate::i18n::tr("（已缩小到 4096）")),
                    _ => (&img.full, ""),
                };
                let mut cb = arboard::Clipboard::new().map_err(|e| crate::tf!("剪贴板不可用：{0}", e))?;
                cb.set_image(arboard::ImageData {
                    width: src.width as usize,
                    height: src.height as usize,
                    bytes: std::borrow::Cow::Borrowed(&src.pixels),
                })
                .map_err(|e| crate::tf!("复制失败：{0}", e))?;
                Ok(crate::tf!("已复制图片{0}", note))
            })();
            let _ = tx.send(r);
            waker.wake();
        });
        self.clip_rx = Some(rx);
    }

    fn copy_text(&mut self, text: String) {
        match arboard::Clipboard::new().and_then(|mut c| c.set_text(text)) {
            Ok(()) => self.toast(crate::i18n::tr("已复制路径")),
            Err(e) => self.toast(crate::tf!("复制失败：{0}", e)),
        }
    }

    fn add_favorite(&mut self, p: PathBuf) {
        let s = p.display().to_string();
        if self.cfg.favorites.iter().any(|f| f.eq_ignore_ascii_case(&s)) {
            self.toast(crate::i18n::tr("已在收藏中"));
            return;
        }
        self.cfg.favorites.push(s);
        self.cfg.save();
        self.toast(crate::tf!("已收藏 {0}", crate::browser::display_name(&p)));
    }

    fn do_menu(&mut self, a: MenuAction, path: PathBuf, idx: Option<usize>) {
        let idx = idx.or_else(|| self.files.iter().position(|e| e.path == path));
        match a {
            MenuAction::Open => {
                if path.is_dir() {
                    self.browse_to(path, true);
                } else if let Some(i) = idx {
                    self.open_index(i);
                }
            }
            MenuAction::Reveal => crate::menu::reveal(&path),
            MenuAction::CopyImage => self.copy_image(path),
            MenuAction::CopyPath => self.copy_text(path.display().to_string()),
            MenuAction::Rename => self.start_rename(path),
            MenuAction::Delete => {
                if let Some(i) = idx {
                    self.delete_at(i);
                } else if path.is_dir() {
                    // 文件夹：交给系统（放不进回收站时系统会先问）
                    if self.current.as_ref().is_some_and(|c| c.starts_with(&path)) {
                        self.stop_video_inner(true);
                    }
                    self.start_file_op(crate::shell::OpKind::Delete, vec![path], None);
                }
            }
            MenuAction::MoveTo(s) | MenuAction::CopyTo(s) => {
                if let Some(i) = idx {
                    self.file_to_slot(i, s, matches!(a, MenuAction::CopyTo(_)));
                }
            }
            MenuAction::SetSlot(s) => {
                if let Some(d) = self.pick_slot(s) {
                    self.toast(crate::tf!("归类目录 {0} → {1}", s + 1, d.display()));
                }
            }
            MenuAction::ShotMarked | MenuAction::ShotClean => self.screenshot(matches!(a, MenuAction::ShotMarked)),
            MenuAction::ExportMarkers => self.export_markers(path),
            MenuAction::AddFavorite => self.add_favorite(path),
            MenuAction::Browse => self.back_to_browser(),
            MenuAction::Settings => self.settings_open = true,
            MenuAction::Pick => self.toggle_picks(vec![path]),
            MenuAction::Compare => self.enter_compare(vec![path]),
            MenuAction::CopyFiles => self.copy_files(vec![path]),
            MenuAction::Cut => self.cut_files(vec![path]),
            MenuAction::Properties => {
                if let Err(e) = crate::shell::properties(self.hwnd(), &[path]) {
                    self.toast(e);
                }
            }
            MenuAction::OpenWith => {
                if let Err(e) = crate::shell::open_with(self.hwnd(), &path) {
                    self.toast(e);
                }
            }
        }
        self.request_redraw();
    }

    fn on_browser_action(&mut self, a: BAction) {
        match a {
            BAction::Navigate(p) => self.browse_to(p, true),
            BAction::Back | BAction::Forward => {
                let cur = self.dir.clone();
                let to = if matches!(a, BAction::Back) { self.browser.back(cur.as_deref()) } else { self.browser.forward(cur.as_deref()) };
                if let Some(p) = to {
                    if p.as_os_str().is_empty() {
                        self.go_home_inner(false);
                    } else {
                        self.browse_to(p, false);
                    }
                }
            }
            BAction::Refresh => {
                self.rescan();
                self.toast(crate::i18n::tr("已刷新"));
            }
            BAction::NewFolder => self.new_folder(),
            BAction::Paste => self.paste(),
            BAction::Cut(paths) => self.cut_files(paths),
            BAction::CopyPaths(paths) => {
                let s = paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\r\n");
                self.copy_text(s);
            }
            BAction::Properties(paths) => {
                if let Err(e) = crate::shell::properties(self.hwnd(), &paths) {
                    self.toast(e);
                }
            }
            BAction::SetListView(on) => {
                self.cfg.list_view = on;
                self.cfg.save();
                self.browser.resend_wants();
                self.browser.reveal(self.browser.selected.clone());
                self.request_redraw();
            }
            BAction::Toast(m) => self.toast(m),
            BAction::GoTo(t) => {
                let t = t.trim().trim_matches('"');
                let p = PathBuf::from(t);
                if p.is_dir() {
                    self.browse_to(p, true);
                } else if p.is_file() {
                    self.open_path(p);
                } else {
                    self.toast(crate::tf!("找不到：{0}", t));
                }
            }
            BAction::Home => self.go_home(),
            BAction::OpenPath(p) => {
                if p.exists() {
                    self.open_path(p);
                } else {
                    self.toast(crate::i18n::tr("找不到了，可能已被移动或删除"));
                    self.browser.recent_gen = u64::MAX;
                }
            }
            BAction::ClearHistory => {
                self.history.clear();
                self.toast(crate::i18n::tr("已清空历史记录"));
                self.request_redraw();
            }
            BAction::OpenFile(i) => self.open_index(i),
            BAction::Sort(s) => self.set_sort(s),
            BAction::ThumbSize(n) => {
                self.cfg.thumb_size = n;
                self.request_redraw();
            }
            BAction::Menu(a, p, i) => self.do_menu(a, p, i),
            BAction::Undo => self.undo(),
            BAction::DragWindow => {
                if let Some(g) = &self.gfx {
                    let _ = g.window.drag_window();
                }
            }
            BAction::Minimize => {
                if let Some(g) = &self.gfx {
                    g.window.set_minimized(true);
                }
            }
            BAction::ToggleMaximize => {
                if let Some(g) = &self.gfx {
                    g.window.set_maximized(!g.window.is_maximized());
                }
            }
            BAction::Close => self.exit_requested = true,
            BAction::Settings => self.settings_open = true,
            BAction::Help => self.help_open = true,
            BAction::PickFolder => {
                #[cfg(windows)]
                if let Some(d) = rfd::FileDialog::new().set_title(crate::i18n::tr("打开文件夹")).pick_folder() {
                    self.browse_to(d, true);
                }
            }
            BAction::PickFile => {
                #[cfg(windows)]
                if let Some(f) = rfd::FileDialog::new().set_title(crate::i18n::tr("打开图片")).add_filter(crate::i18n::tr("图片"), scan::IMAGE_EXTS).pick_file() {
                    self.open_path(f);
                }
            }
            BAction::AddFavorite(p) => self.add_favorite(p),
            BAction::RemoveFavorite(i) => {
                if i < self.cfg.favorites.len() {
                    self.cfg.favorites.remove(i);
                    self.cfg.save();
                }
            }
            BAction::Selected(p) => self.loader.focus(&p, &[]),
            BAction::Want(list) => self.thumbs.want(list),
            BAction::Warm(list) => self.thumbs.warm(list),
            BAction::Batch(a, paths) => match a {
                MenuAction::Delete => self.batch_delete(paths),
                MenuAction::MoveTo(s) => self.batch_slot(paths, s, false),
                MenuAction::CopyTo(s) => self.batch_slot(paths, s, true),
                MenuAction::Pick => self.toggle_picks(paths),
                MenuAction::Compare => self.enter_compare(paths),
                MenuAction::CopyFiles => self.copy_files(paths),
                MenuAction::Cut => self.cut_files(paths),
                MenuAction::CopyPath => self.on_browser_action(BAction::CopyPaths(paths)),
                MenuAction::Properties => self.on_browser_action(BAction::Properties(paths)),
                a => {
                    if let Some(p) = paths.into_iter().next() {
                        self.do_menu(a, p, None);
                    }
                }
            },
            BAction::DragOut(paths) => self.drag_out(paths),
        }
    }

    /// 缩略图缓存搬家（后台进行，跨盘可能要几秒）
    fn relocate_cache(&mut self, dir: Option<PathBuf>) {
        let target = dir.clone().unwrap_or_else(crate::store::default_cache_dir);
        self.cfg.cache_dir = dir.map(|d| d.display().to_string()).unwrap_or_default();
        self.cfg.save();
        let store = self.thumbs.store.clone();
        let (tx, rx) = crossbeam_channel::bounded(1);
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let r = store.relocate(&target).map(|()| crate::tf!("缩略图缓存已移到 {0}", target.display()));
            let _ = tx.send(r);
            waker.wake();
        });
        self.clip_rx = Some(rx);
        self.toast(crate::i18n::tr("正在移动缩略图缓存…"));
    }

    fn on_settings(&mut self, o: crate::settings::SettingsOut) {
        if o.upscale_changed {
            crate::view::set_upscale_max(self.cfg.upscale_max);
            self.refit_or_clamp();
            self.request_redraw();
        }
        if let Some(v) = &self.video
            && v.status().looping != self.cfg.video_loop
        {
            v.set_loop(self.cfg.video_loop);
            self.video_status.looping = self.cfg.video_loop;
        }
        if o.color_changed {
            self.apply_color_management();
        }
        if o.budget_changed {
            self.loader.set_budget(self.cfg.cache_budget_mb as usize * 1_048_576);
        }
        if let Some(i) = o.pick_slot {
            self.pick_slot(i);
        }
        if o.clear_thumbs {
            let store = self.thumbs.store.clone();
            std::thread::spawn(move || store.clear());
            self.browser.clear_thumbs();
            self.toast(crate::i18n::tr("已清空缩略图缓存"));
        }
        if let Some(dir) = o.move_cache {
            self.relocate_cache(dir);
        }
        #[cfg(windows)]
        if o.pick_cache_dir
            && let Some(d) = rfd::FileDialog::new().set_title(crate::i18n::tr("选择缩略图缓存位置")).pick_folder()
        {
            self.relocate_cache(Some(d));
        }
        #[cfg(windows)]
        if o.pick_backdrop
            && let Some(f) = rfd::FileDialog::new().set_title(crate::i18n::tr("选择背景图片")).add_filter(crate::i18n::tr("图片"), &["jpg", "jpeg", "png", "webp", "bmp"]).pick_file()
        {
            self.cfg.backdrop = f.display().to_string();
        }
        if o.theme_changed || o.pick_backdrop {
            self.refresh_theme();
        }
        if o.keys_changed {
            self.keymap = crate::keymap::Keymap::build(&self.cfg.keys);
        }
        if let Some(on) = o.assoc {
            let r = if on { crate::assoc::register() } else { crate::assoc::unregister() };
            match r {
                Ok(()) if on => {
                    self.toast(crate::i18n::tr("已登记，在系统设置里把 SwiftView 设为默认即可"));
                    crate::assoc::open_settings();
                }
                Ok(()) => self.toast(crate::i18n::tr("已取消登记")),
                Err(e) => self.toast(e),
            }
        }
        if o.open_default_apps {
            crate::assoc::open_settings();
        }
        if o.history_toggled {
            self.history.set_enabled(self.cfg.history);
            self.toast(if self.cfg.history { crate::i18n::tr("已开启历史记录") } else { crate::i18n::tr("已关闭历史记录，并清空了已有记录") });
        }
        if o.clear_history {
            self.history.clear();
            self.toast(crate::i18n::tr("已清空历史记录"));
        }
        if o.clear_picks {
            self.marks.clear_picks();
            self.toast(crate::i18n::tr("已清空精选"));
        }
        if o.clear_marks {
            self.marks.clear_markers();
            self.toast(crate::i18n::tr("已清空视频标记记录"));
        }
        #[cfg(windows)]
        if o.pick_shot_dir
            && let Some(d) = rfd::FileDialog::new().set_title(crate::i18n::tr("选择截图保存位置")).pick_folder()
        {
            self.cfg.shot_dir = d.display().to_string();
        }
        #[cfg(windows)]
        if o.pick_ffmpeg
            && let Some(f) = rfd::FileDialog::new().set_title(crate::i18n::tr("选择 ffmpeg.exe")).add_filter("ffmpeg", &["exe"]).pick_file()
        {
            self.cfg.ffmpeg_path = f.display().to_string();
        }
        if o.clear_sorts {
            self.sorts.clear();
            self.toast(crate::i18n::tr("已清空文件夹排序记忆"));
        }
        if o.lang_changed {
            crate::i18n::set(crate::i18n::Lang::resolve(&self.cfg.lang));
            // 日文用日文字体显示汉字；字体后台重新加载，期间沿用旧字体
            self.font_rx = Some(crate::fonts::load_async());
            self.browser.lang_changed();
            self.meta = None;
            self.meta_rx = None;
        }
        if o.close {
            self.settings_open = false;
            self.cfg.save();
        }
        self.request_redraw();
    }

    // ───────────────────────── 色彩管理 ─────────────────────────

    fn refresh_monitor_icc(&mut self) {
        let Some(g) = &self.gfx else { return };
        let name = g.window.current_monitor().and_then(|m| m.name());
        if name == self.monitor_name {
            return;
        }
        self.monitor_name = name.clone();
        let icc = name.as_deref().and_then(crate::color::monitor_icc);
        if self.color.set_display(icc) {
            // 显示器 ICC 变了：清缓存并重新解码（保留当前画面直到新结果就绪）
            self.loader.clear_cache();
            if self.shown.is_none() {
                return self.refocus_loader();
            }
            self.stale_shown = true;
            self.refocus_loader();
            if let Some(n) = self.color.display_name() {
                self.toast(crate::tf!("显示器色彩配置：{0}", n));
            }
        }
    }

    fn toggle_color_management(&mut self) {
        self.cfg.color_management = !self.cfg.color_management;
        self.cfg.save();
        self.apply_color_management();
    }

    fn apply_color_management(&mut self) {
        let on = self.cfg.color_management;
        self.color.enabled.store(on, std::sync::atomic::Ordering::Relaxed);
        self.loader.clear_cache();
        self.stale_shown = self.shown.is_some();
        self.meta = None;
        self.refocus_loader();
        self.toast(if on { crate::i18n::tr("色彩管理：开") } else { crate::i18n::tr("色彩管理：关") });
    }

    // ───────────────────────── 动图 ─────────────────────────

    fn tick_animation(&mut self) {
        let Some(p) = self.play.as_mut() else { return };
        let now = Instant::now();
        if now < p.next {
            return;
        }
        let Some(frames) = self.shown.as_ref().and_then(|s| s.anim.as_ref()) else {
            self.play = None;
            return;
        };
        p.frame = (p.frame + 1) % frames.len();
        let (f, ms) = &frames[p.frame];
        p.next = (p.next + Duration::from_millis(*ms as u64)).max(now);
        if let Some(g) = self.gfx.as_mut() {
            g.images.set_frame(&g.gpu.device, &g.gpu.queue, f);
            g.window.request_redraw();
        }
    }

    fn refocus_loader(&self) {
        let Some(cur) = &self.current else { return };
        let mut neighbors = Vec::new();
        if let Some(i) = self.index {
            for d in PRELOAD_ORDER {
                let j = i as isize + d;
                if j >= 0 && (j as usize) < self.files.len() {
                    neighbors.push(self.files[j as usize].path.clone());
                }
            }
        }
        self.loader.focus(cur, &neighbors);
    }

    fn go(&mut self, delta: isize) {
        if self.files.is_empty() || delta == 0 {
            return;
        }
        // 浏览页开着过滤（仅图片 / 仅精选 / 搜索）时，跳过被滤掉的文件
        let n = self.files.len() as isize;
        let step = delta.signum();
        let mut left = delta.abs();
        let mut i = self.index.map_or(if step > 0 { -1 } else { n }, |i| i as isize);
        loop {
            i += step;
            if i < 0 || i >= n {
                self.toast(if i < 0 { crate::i18n::tr("已经是第一张") } else { crate::i18n::tr("已经是最后一张") });
                return;
            }
            if self.browser.passes(&self.files[i as usize], &self.marks) {
                left -= 1;
                if left == 0 {
                    break;
                }
            }
        }
        self.go_to(i as usize);
    }

    fn go_to(&mut self, i: usize) {
        if i >= self.files.len() || Some(i) == self.index {
            return;
        }
        self.index = Some(i);
        let e = &self.files[i];
        let (p, s) = (e.path.clone(), e.size);
        self.set_current(p, Some(s));
        self.request_redraw();
    }

    // ───────────────────────── 后台结果 ─────────────────────────

    /// 收缩略图结果。每次最多处理一小批（建纹理在界面线程上做），剩下的下一帧接着处理，
    /// 这样一大批缓存命中同时回来时界面也不会卡住。
    fn drain_thumbs(&mut self) {
        let mut got_thumb = false;
        let t0 = Instant::now();
        let mut n = 0;
        while n < 64 && t0.elapsed() < Duration::from_millis(8) {
            let Ok(d) = self.thumbs.rx.try_recv() else { break };
            if let Some(g) = &self.gfx {
                // 纯预热完成不用重画（视频要显示时长角标除外）
                got_thumb |= !d.warm || d.duration.is_some();
                self.browser.on_thumb(&g.egui_ctx, d);
                self.perf_thumbs += 1;
            }
            n += 1;
        }
        // 没处理完的留到下一帧
        if (got_thumb || !self.thumbs.rx.is_empty()) && self.screen == Screen::Browser {
            self.request_redraw();
        }
    }

    fn poll_background(&mut self) {
        self.waker.clear();
        if self.browser.poll_tree() {
            self.request_redraw();
        }
        self.poll_backdrop();
        self.poll_probe();
        self.drive_scrub();
        if let Some(rx) = &self.scan_rx
            && let Ok(res) = rx.try_recv()
        {
            self.scan_rx = None;
            self.on_scan(res);
        }
        if let Some(rx) = &self.font_rx
            && let Ok(bytes) = rx.try_recv()
        {
            self.font_rx = None;
            if let Some(g) = &self.gfx {
                crate::fonts::install(&g.egui_ctx, bytes);
            }
        }
        while let Ok(out) = self.ops.rx.try_recv() {
            self.on_op_outcome(out);
        }
        while let Ok(d) = self.fop_rx.try_recv() {
            self.on_file_op(d);
        }
        self.drain_thumbs();
        if let Some(rx) = &self.clip_rx
            && let Ok(r) = rx.try_recv()
        {
            self.clip_rx = None;
            match r {
                Ok(m) | Err(m) => self.toast(m),
            }
            if std::mem::take(&mut self.paste_rescan) {
                self.rescan();
            }
        }
        if let Some((p, rx)) = &self.meta_rx
            && let Ok(m) = rx.try_recv()
        {
            if Some(p) == self.current.as_ref() {
                self.meta = Some(Arc::new(m));
            }
            self.meta_rx = None;
            self.request_redraw();
        }
        self.poll_capture();
        self.poll_current();
        self.poll_compare();
        self.ensure_meta();
    }

    fn on_scan(&mut self, res: ScanResult) {
        if self.dir.as_ref() != Some(&res.dir) {
            return; // 已经切到别的文件夹
        }
        self.scanning = false;
        if let Some(e) = &res.error {
            self.toast(crate::tf!("无法读取文件夹：{0}", e));
        }
        // 刷新后内容没变：什么都不动（避免切回窗口时整个文件夹重新排缩略图队列）
        let same = self.files.len() == res.entries.len()
            && self.dirs.len() == res.dirs.len()
            && self.files.iter().zip(&res.entries).all(|(a, b)| a.path == b.path && a.size == b.size && a.modified == b.modified)
            && self.dirs.iter().zip(&res.dirs).all(|(a, b)| a.path == b.path);
        if same && self.rename_after_scan.is_none() && (!self.files.is_empty() || !self.dirs.is_empty()) {
            self.quiet_rescan = false;
            self.request_redraw();
            return;
        }
        self.files = res.entries;
        self.dirs = res.dirs;
        self.files_gen += 1;
        if let Some(p) = self.rename_after_scan.take() {
            self.browser.reveal(Some(p.clone()));
            self.start_rename(p);
        }
        // 选中的东西已经不在了（被外部删除 / 移走）
        if self.screen == Screen::Browser
            && let Some(sel) = &self.browser.selected
            && !self.files.iter().any(|e| &e.path == sel)
            && !self.dirs.iter().any(|d| &d.path == sel)
        {
            self.browser.selected = None;
        }
        if !self.browser.multi.is_empty() {
            let have: std::collections::HashSet<&Path> = self.files.iter().map(|e| e.path.as_path()).collect();
            self.browser.multi.retain(|p| have.contains(p.as_path()));
            self.browser.sel_ver += 1;
        }
        self.perf_scan = Some(crate::tf!("{0} 张 · 枚举 {1:.1} ms · 排序 {2:.1} ms", self.files.len(), res.enum_time.as_secs_f64() * 1000.0, res.sort_time.as_secs_f64() * 1000.0));
        match &self.current {
            Some(cur) => {
                let name = cur.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                self.index = self
                    .files
                    .iter()
                    .position(|e| e.path == *cur)
                    .or_else(|| self.files.iter().position(|e| e.name.eq_ignore_ascii_case(&name)));
                if let Some(i) = self.index {
                    self.current_size.get_or_insert(self.files[i].size);
                }
                self.refocus_loader();
            }
            None if !self.files.is_empty() && self.screen == Screen::Viewer => {
                self.index = None;
                self.go_to(0);
            }
            None => {}
        }
        if self.screen == Screen::Viewer && !std::mem::take(&mut self.quiet_rescan) {
            self.update_perf_toast();
        }
        self.request_redraw();
    }

    fn set_sort(&mut self, spec: SortSpec) {
        self.sort = spec;
        if let Some(d) = &self.dir {
            self.sorts.set(d, spec);
        }
        scan::sort_entries(&mut self.files, spec);
        self.files_gen += 1;
        self.index = self.current.as_ref().and_then(|c| self.files.iter().position(|e| &e.path == c));
        self.browser.reveal(self.browser.selected.clone());
        self.request_redraw();
    }

    /// 当前图解码完成则上传 GPU 并显示。
    fn poll_current(&mut self) {
        let Some(cur) = self.current.clone() else { return };
        if crate::video::is_video_path(&cur) {
            self.poll_video();
            return;
        }
        let Some(g) = self.gfx.as_mut() else { return }; // 窗口还没建好：等 resumed 后再取
        let showing_preview = self.shown.as_ref().is_some_and(|s| s.provisional);
        if g.images.current_path() == Some(&cur) && !self.stale_shown && !showing_preview {
            return;
        }
        match self.loader.get(&cur) {
            // 已经在显示预览：只有来了更清晰的才换
            Some(Slot::Preview(p))
                if g.images.current_path() == Some(&cur)
                    && self.shown.as_ref().is_some_and(|s| s.preview.as_ref().map_or(0, |i| i.width) >= p.preview.as_ref().map_or(0, |i| i.width)) => {}
            Some(Slot::Ready(img) | Slot::Preview(img)) => {
                // 从低清预览换成完整图：尺寸相同，保持当前视图不重新适配
                let keep_view = showing_preview && g.images.current_path() == Some(&cur);
                let t = Instant::now();
                // 导航切图时淡入淡出；预览→完整图、ICC 刷新时直接替换
                let fade = (!keep_view && !self.stale_shown && g.images.image.is_some() && self.cfg.crossfade)
                    .then_some((self.view.origin_arr(), self.view.scale));
                g.images.set_image(&g.gpu.device, &g.gpu.queue, cur, img.clone(), fade);
                let upload_ms = t.elapsed().as_secs_f64() * 1000.0;
                let win = win_size(&g.gpu);
                if !self.stale_shown && !keep_view {
                    let (dw, dh) = g.images.image.as_ref().map_or((img.width(), img.height()), |i| i.dims());
                    self.view = View::fit(V2::new(dw as f32, dh as f32), win);
                }
                self.stale_shown = false;
                self.play = img
                    .anim
                    .as_ref()
                    .map(|f| AnimState { frame: 0, next: Instant::now() + Duration::from_millis(f[0].1 as u64) });
                if self.perf_frame.is_none() && !img.provisional && self.started.elapsed() < Duration::from_secs(8) {
                    self.perf_frame = Some(crate::tf!("首帧 {0:.0} ms（解码 {1:.0} ms · 上传 {2:.0} ms）", self.started.elapsed().as_secs_f64() * 1000.0, img.decode_ms, upload_ms));
                    self.update_perf_toast();
                }
                let dims = (img.width(), img.height());
                self.shown = Some(img);
                self.error = None;
                self.fit_window_late(dims);
                self.request_redraw();
            }
            Some(Slot::Failed(e)) if self.error.as_deref() != Some(&*e) => {
                self.error = Some(e);
                g.images.clear();
                self.shown = None;
                self.play = None;
                self.stale_shown = false;
                self.request_redraw();
            }
            Some(Slot::Failed(_)) | None => {}
        }
    }

    fn update_perf_toast(&mut self) {
        let parts: Vec<&str> = [self.perf_frame.as_deref(), self.perf_scan.as_deref()].into_iter().flatten().collect();
        if !parts.is_empty() {
            self.toast = Some(Toast::new(parts.join("   |   ")));
        }
    }

    fn toast(&mut self, s: impl Into<String>) {
        self.toast = Some(Toast::new(s));
        self.request_redraw();
    }

    fn request_redraw(&self) {
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
    }

    // ───────────────────────── 视图 ─────────────────────────

    fn img_size(&self) -> Option<V2> {
        let g = self.gfx.as_ref()?;
        let i = g.images.image.as_ref()?;
        let (w, h) = i.dims();
        Some(V2::new(w as f32, h as f32))
    }

    /// 查看时旋转 90°（不改文件，换图后复原）
    fn rotate_view(&mut self, cw: bool) {
        if self.video.is_some() || self.compare.is_some() {
            return;
        }
        let Some(g) = self.gfx.as_mut() else { return };
        if g.images.rotate(cw).is_none() {
            return;
        }
        let rot = g.images.image.as_ref().map_or(0, |i| i.rot);
        self.zoom_anim = None;
        self.hold = None;
        self.reset_fit();
        let deg = [0, 90, 180, 270][rot as usize % 4];
        self.toast(if deg == 0 { crate::i18n::tr("已转回原方向").to_string() } else { crate::tf!("已旋转 {0}°（仅查看，不改文件）", deg) });
    }

    fn full_win(&self) -> V2 {
        self.gfx.as_ref().map_or(V2::new(1.0, 1.0), |g| win_size(&g.gpu))
    }

    /// 图片可用区域：抽屉打开时让出右侧宽度
    fn win(&self) -> V2 {
        let mut w = self.full_win();
        if self.drawer_open
            && let Some(g) = &self.gfx
        {
            w.x = (w.x - crate::drawer::WIDTH * g.window.scale_factor() as f32).max(200.0);
        }
        w
    }

    fn refit_or_clamp(&mut self) {
        if let Some(img) = self.img_size() {
            let win = self.win();
            if self.view.mode == Mode::Fit {
                self.view = View::fit(img, win);
            } else {
                self.view.clamp(img, win);
            }
        }
    }

    fn show_zoom_badge(&mut self) {
        self.zoom_badge = Some(Instant::now());
    }

    fn reset_fit(&mut self) {
        if let Some(img) = self.img_size() {
            self.view = View::fit(img, self.win());
            self.zoom_anim = None;
            self.show_zoom_badge();
            self.request_redraw();
        }
    }

    fn zoom_by(&mut self, factor: f32, anchor: V2) {
        let Some(img) = self.img_size() else { return };
        self.hold = None;
        let from = self.zoom_anim.map_or(self.view.scale, |a| a.target);
        let mut target = (from * factor).clamp(crate::view::MIN_SCALE, crate::view::MAX_SCALE);
        // 经过 100% 时吸附一次，方便精确看原图
        if (from < 1.0 && target > 1.0) || (from > 1.0 && target < 1.0) {
            target = 1.0;
        }
        // 缩小到适应窗口以下时吸附到适应窗口
        let fit = fit_scale(img, self.win());
        if from > fit && target < fit {
            target = fit;
        }
        self.zoom_anim = Some(ZoomAnim { anchor, target });
        self.show_zoom_badge();
        self.request_redraw();
    }

    fn center(&self) -> V2 {
        let w = self.win();
        V2::new(w.x / 2.0, w.y / 2.0)
    }

    // ───────────────────────── 窗口 ─────────────────────────

    fn create_window(&mut self, el: &ActiveEventLoop) {
        let monitors: Vec<_> = el.available_monitors().collect();
        let areas: Vec<Rect> = monitors.iter().map(winpos::work_area).collect();
        // 新窗口开在鼠标所在的屏幕（也就是双击图片的那块）
        let mon = winpos::at_cursor(&monitors).or_else(|| el.primary_monitor()).or_else(|| monitors.first().cloned());
        let (area, scale) = mon.as_ref().map_or((Rect::new(0, 0, 1280, 800), 1.0), |m| (winpos::work_area(m), m.scale_factor()));

        // 按图片开窗口：文件头一般十几毫秒就读到，这段时间 GPU 也还没准备好，不算白等。
        // 硬盘在休眠时不等，先开默认大小，读到尺寸后再贴合
        let mut rect = None;
        if self.fit_pending
            && let Some(rx) = &self.probe_rx
            && let Ok(p) = rx.recv_timeout(Duration::from_millis(400).saturating_sub(self.started.elapsed()))
        {
            self.probe_rx = None;
            if p.is_dir {
                self.fit_pending = false;
                self.browse_to(p.path, true);
            } else if let Some(dims) = p.dims {
                self.fit_pending = false;
                rect = Some(winpos::fit_image(dims, area, scale, crate::view::upscale_max() as f64));
            }
        }
        let by_image = rect.is_some() || self.fit_pending;
        // 上次的窗口位置：超出屏幕的部分推回来。几乎占满整屏的旧尺寸
        // （之前全屏 / 贴边最大化时误记下的）不再沿用，改回默认大小
        let saved = self.cfg.window.filter(|_| !by_image);
        let maximized = saved.is_some_and(|w| w.maximized);
        let rect = rect
            .or_else(|| {
                let w = saved?;
                let r = winpos::restore(Rect::new(w.x, w.y, w.w, w.h), &areas)?;
                let too_big = areas.iter().any(|a| r.w as f64 >= a.w as f64 * 0.92 && r.h as f64 >= a.h as f64 * 0.92);
                (maximized || !too_big).then_some(r)
            })
            .unwrap_or_else(|| winpos::default_rect(area, scale));
        let (size, pos) = (PhysicalSize::new(rect.w, rect.h), PhysicalPosition::new(rect.x, rect.y));
        self.auto_size = by_image.then_some(size);
        let mut attrs = Window::default_attributes()
            .with_title("SwiftView")
            .with_decorations(false)
            .with_resizable(true)
            // 先摆好位置再显示（紧接着就显示，不等首帧）
            .with_visible(false)
            .with_inner_size(size)
            .with_min_inner_size(LogicalSize::new(320.0, 240.0))
            .with_window_icon(winit::window::Icon::from_rgba(include_bytes!("../assets/icon64.rgba").to_vec(), 64, 64).ok());
        attrs = attrs.with_position(pos);
        #[cfg(windows)]
        {
            use winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};
            attrs = attrs.with_undecorated_shadow(true).with_corner_preference(CornerPreference::Round);
        }
        let t_win = Instant::now();
        let window = Arc::new(el.create_window(attrs).expect("create window"));
        // 窗口先在主屏建出来再移过去；两块屏幕缩放比例不同时系统会按比例改掉大小，所以到位后再设一次
        if window.inner_size() != size {
            let _ = window.request_inner_size(size);
            window.set_outer_position(pos);
        }
        if maximized {
            window.set_maximized(true);
        }
        window.set_visible(true);
        let t_gpu = Instant::now();
        let early = self.early_gpu.take().unwrap_or_else(crate::gpu::spawn_early);
        let (gpu, images, egui_renderer) = match Gpu::new(window.clone(), early) {
            Ok(g) => g,
            Err(e) => {
                log::error!("{e}");
                crate::crash::fatal(&crate::tf!("GPU 初始化失败：{0}", e));
                el.exit();
                return;
            }
        };
        let t_ui = Instant::now();
        let egui_ctx = egui::Context::default();
        crate::theme::apply(&egui_ctx);
        let egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &*window,
            Some(window.scale_factor() as f32),
            None,
            Some(gpu.max_texture_side() as usize),
        );
        let ms = |a: Instant, b: Instant| b.saturating_duration_since(a).as_millis();
        let now = Instant::now();
        log::info!(
            "启动耗时：进程到建窗口 {} ms · 建窗口 {} ms · 等 GPU {} ms · 界面 {} ms · 窗口 {:?}",
            ms(self.started, t_win),
            ms(t_win, t_gpu),
            ms(t_gpu, t_ui),
            ms(t_ui, now),
            rect
        );
        self.gfx = Some(Gfx { window, gpu, egui_ctx, egui_state, egui_renderer, images, cmp: Vec::new() });
        self.refresh_theme();
        self.track_window();
        self.refresh_monitor_icc();
        self.poll_background();
        self.request_redraw();
    }

    fn poll_probe(&mut self) {
        let Some(p) = self.probe_rx.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
        self.probe_rx = None;
        if self.current.as_ref() != Some(&p.path) {
            return;
        }
        if p.is_dir {
            // 名字带图片扩展名的文件夹
            self.fit_pending = false;
            self.browse_to(p.path, true);
        } else if let Some(d) = p.dims {
            self.fit_window_late(d);
        }
    }

    /// 建窗口时没等到图片尺寸（硬盘休眠、视频、HEIC）：知道后贴合一次。用户已经动过窗口就不再改
    fn fit_window_late(&mut self, dims: (u32, u32)) {
        if !self.fit_pending || self.gfx.is_none() {
            return;
        }
        self.fit_pending = false;
        if !self.auto_untouched() {
            return;
        }
        let Some(g) = &self.gfx else { return };
        let Some(m) = g.window.current_monitor() else { return };
        let r = winpos::fit_image(dims, winpos::work_area(&m), m.scale_factor(), crate::view::upscale_max() as f64);
        log::info!("按图片 {dims:?} 调整窗口 {r:?}");
        self.auto_size = Some(PhysicalSize::new(r.w, r.h));
        self.move_window(r);
    }

    fn move_window(&self, r: Rect) {
        let Some(g) = &self.gfx else { return };
        let _ = g.window.request_inner_size(PhysicalSize::new(r.w, r.h));
        g.window.set_outer_position(PhysicalPosition::new(r.x, r.y));
    }

    /// 窗口还是按图片开的那个大小（没被手动拉伸、最大化、全屏）
    fn auto_untouched(&self) -> bool {
        let (Some(g), Some(a)) = (&self.gfx, self.auto_size) else { return false };
        let s = g.window.inner_size();
        g.window.fullscreen().is_none() && !g.window.is_maximized() && s.width.abs_diff(a.width) <= 2 && s.height.abs_diff(a.height) <= 2
    }

    /// 从按图片开的窗口回到浏览页：竖图的窄窗口放不下文件列表，换回上次浏览时的大小
    fn leave_auto_size(&mut self) {
        self.fit_pending = false;
        let untouched = self.auto_untouched();
        self.auto_size = None;
        if untouched
            && let Some(g) = &self.gfx
            && let Some(m) = g.window.current_monitor()
        {
            let area = winpos::work_area(&m);
            let (p, s) = (g.window.outer_position().unwrap_or_default(), g.window.inner_size());
            let old = Rect::new(p.x, p.y, s.width, s.height);
            match self.cfg.window {
                Some(w) if w.maximized => g.window.set_maximized(true),
                Some(w) if (w.w as f64) < area.w as f64 * 0.92 || (w.h as f64) < area.h as f64 * 0.92 => self.move_window(winpos::recenter(old, w.w, w.h, area)),
                _ => {
                    let d = winpos::default_rect(area, m.scale_factor());
                    self.move_window(winpos::recenter(old, d.w, d.h, area));
                }
            }
        }
        self.track_window();
    }

    fn render(&mut self) {
        let t0 = Instant::now();
        PERF_MARKS.with(|m| m.borrow_mut().clear());
        self.render_frame();
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        let thumbs = std::mem::take(&mut self.perf_thumbs);
        // 卡顿诊断：一帧超过阈值（默认 150 ms，环境变量 SV_PERF_MS 可改）记一行，带各阶段耗时
        static LIMIT: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
        let limit = *LIMIT.get_or_init(|| std::env::var("SV_PERF_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(150.0));
        let quiet = limit >= 100.0 && self.perf_logged.is_some_and(|t| t.elapsed() < Duration::from_secs(1));
        if ms > limit && !quiet {
            self.perf_logged = Some(Instant::now());
            let mut last = t0;
            let parts: Vec<String> = PERF_MARKS.with(|m| {
                m.borrow()
                    .iter()
                    .map(|(name, t)| {
                        let d = t.saturating_duration_since(last).as_secs_f32() * 1000.0;
                        last = *t;
                        format!("{name} {d:.0}")
                    })
                    .collect()
            });
            log::warn!(
                "界面卡顿：一帧 {ms:.0} ms（{:?}，本帧处理缩略图 {thumbs} 张，文件 {} 个）[{}]",
                self.screen,
                self.files.len(),
                parts.join(" · ")
            );
        }
    }

    fn render_frame(&mut self) {
        self.thumbs.set_warm_active(self.screen == Screen::Browser);
        perf_mark("开始");
        if self.screen == Screen::Browser {
            self.drain_thumbs();
        }
        if self.screen == Screen::Compare {
            self.poll_compare();
        }
        // 平滑缩放动画
        if let (Some(a), Some(img)) = (self.zoom_anim, self.img_size()) {
            let win = self.win();
            if !self.view.step_anim(&a, img, win) {
                self.zoom_anim = None;
            }
        }
        let now = Instant::now();
        let shown_matches = self.is_current_shown();
        let overlay_hud = self.hud_info();
        let empty = self.current.is_none() && !self.scanning;
        let toast = self.toast.as_ref().filter(|t| t.until > now).map(|t| Toast { text: t.text.clone(), start: t.start, until: t.until });
        let zoom_badge = self.zoom_badge.filter(|t| now.duration_since(*t).as_secs_f32() < 1.0).map(|t| (self.view.scale * self.video_px_ratio(), t));
        let provisional = shown_matches && self.shown.as_ref().is_some_and(|s| s.provisional);
        let loading = self.current.is_some()
            && (!shown_matches || provisional)
            && self.error.is_none()
            && now.duration_since(self.loading_since) > Duration::from_millis(120);
        // 大图还没解出来（机械硬盘上读几十 MB 要一两秒）：先把浏览页的缩略图放大顶上，解完再换清晰的
        let placeholder = (self.screen == Screen::Viewer && loading && !shown_matches && self.video.is_none())
            .then(|| self.current.as_ref().and_then(|p| self.browser.thumb_texture(p)))
            .flatten();
        let error = self.error.as_ref().map(|e| {
            let name = self.current.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            (name, e.to_string())
        });
        let subtitle = {
            let mut v = Vec::new();
            if let (Some(i), n) = (self.index, self.files.len()) {
                v.push(format!("{} / {}", i + 1, n));
            }
            if let Some(img) = self.shown.as_ref().filter(|_| shown_matches) {
                v.push(format!("{} × {}", img.width(), img.height()));
                v.push(crate::i18n::tr(img.format).to_string());
            }
            v.join("  ·  ")
        };

        let screen = self.screen;
        let slots = self.slot_names();
        let stats = self.settings_open.then(|| crate::settings::Stats {
            thumb_cache_bytes: self.thumbs.store.file_size(),
            thumb_cache_ok: self.thumbs.store.available(),
            thumb_cache_dir: self.thumbs.store.dir(),
            folder_sorts: self.sorts.len(),
            video_marks: self.marks.video_count(),
            picks: self.marks.pick_count(),
            history: self.history.count(),
            assoc_registered: crate::assoc::is_registered(),
            mem_cache_bytes: self.loader.cached_bytes() as u64,
        });
        let maximized = self.gfx.as_ref().is_some_and(|g| g.window.is_maximized());
        let viewer_menu = self.viewer_menu;
        let has_current = self.current.is_some();
        let bar_alpha = self.video_bar_alpha(now);
        let nav_alpha = self.nav_alpha(now);
        let nav_prev = self.index.is_some_and(|i| i > 0);
        let nav_next = self.index.is_some_and(|i| i + 1 < self.files.len());
        let mut nav_out = crate::navui::NavOut::default();
        let smooth = self.smooth_upscale();
        let vstatus = self.video_status.clone();
        let preview_tex = self.preview_tex.clone();
        let show_spinner = self.seek_since.is_some_and(|t| now.duration_since(t) > Duration::from_millis(150)) && screen == Screen::Viewer;
        let mut bar_out = crate::videobar::BarOut::default();
        // 对比模式各格的信息
        let cmp_info: Vec<crate::compare::CellInfo> = match (&self.compare, &self.gfx) {
            (Some(c), Some(g)) if screen == Screen::Compare => c
                .cells
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let dims = g.cmp.get(i).and_then(|r| r.image.as_ref()).filter(|im| im.path == *p).map(|im| V2::new(im.width as f32, im.height as f32));
                    let error = match self.loader.get(p) {
                        Some(Slot::Failed(e)) => Some(e.to_string()),
                        _ => None,
                    };
                    crate::compare::CellInfo {
                        name: p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                        dims,
                        picked: self.marks.is_picked(p),
                        error,
                    }
                })
                .collect(),
            _ => Vec::new(),
        };
        let hold_scale = self.cfg.hold_scale;
        let mut cmp_out = Vec::new();
        if screen == Screen::Browser && self.dir.is_none() && self.browser.recent_gen != self.history.version {
            self.browser.recent = self.history.recent(8);
            self.browser.recent_gen = self.history.version;
        }

        let Some(g) = self.gfx.as_mut() else { return };
        let gpu = &mut g.gpu;
        let (w, h) = (gpu.config.width, gpu.config.height);
        perf_mark("准备");
        let pending = screen == Screen::Viewer && g.images.prepare(
            &gpu.device,
            &gpu.queue,
            &ViewParams {
                viewport: [w as f32, h as f32],
                origin: [self.view.origin.x, self.view.origin.y],
                scale: self.view.scale,
                bg: crate::theme::canvas(),
                checker: [crate::theme::checker_a(), crate::theme::checker_b()],
                smooth,
            },
        );

        let mut raw = g.egui_state.take_egui_input(&g.window);
        if std::mem::take(&mut self.inject_release) {
            let pos = g.egui_ctx.input(|i| i.pointer.latest_pos()).unwrap_or_default();
            raw.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
        }
        if std::mem::take(&mut self.swallow_keys) {
            raw.events.retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_)));
        }
        let drawer_open = self.drawer_open;
        let meta = self.meta.clone();
        let meta_loading = self.meta_rx.is_some() || (meta.is_none() && self.current.is_some());
        let mut copied: Option<String> = None;
        let mut close_drawer = false;
        let mut overlay = hud::Overlay { hud: overlay_hud, toast: toast.as_ref(), zoom_badge, loading, empty, error, right_inset: 0.0, bottom_inset: 0.0 };
        if screen != Screen::Viewer {
            overlay = hud::Overlay { hud: None, toast: toast.as_ref(), zoom_badge: None, loading: false, empty: false, error: None, right_inset: 0.0, bottom_inset: 0.0 };
        }
        let mut b_actions: Vec<BAction> = Vec::new();
        let mut menu_action: Option<MenuAction> = None;
        let mut menu_closed = false;
        let mut rename_out = RenameOut::None;
        let mut settings_out = None;
        let mut help_out: Option<crate::help::HelpOut> = None;
        let help_open = self.help_open;
        let help_scope = match screen {
            Screen::Viewer if self.video.is_some() => crate::keymap::V,
            Screen::Viewer => crate::keymap::I,
            _ => crate::keymap::B,
        };
        let modal = self.settings_open || self.help_open || self.rename.is_some();
        if self.settings_open || self.help_open {
            // 对话框打开时收起看图信息条，免得压在对话框上
            overlay.hud = None;
            overlay.zoom_badge = None;
        }
        let listing = Listing {
            dir: self.dir.as_deref(),
            files: &self.files,
            dirs: &self.dirs,
            scanning: self.scanning,
            sort: self.sort,
            generation: self.files_gen,
            maximized,
            keymap: &self.keymap,
            marks: &self.marks,
        };
        let compare = &mut self.compare;
        let browser = &mut self.browser;
        let cfg = &mut self.cfg;
        let rename = &mut self.rename;
        let settings_ui = &mut self.settings_ui;
        let keymap = &self.keymap;
        let is_video = self.video.is_some();
        let clip = self.clip;
        let cur_picked = self.current.as_ref().is_some_and(|p| self.marks.is_picked(p));
        let cur_marks: Vec<f64> = self.current.as_ref().filter(|_| is_video).map(|p| self.marks.markers(p).to_vec()).unwrap_or_default();
        perf_mark("图像上传");
        let mut out = g.egui_ctx.run_ui(raw, |ui| {
            match screen {
                Screen::Browser => {
                    b_actions = browser.ui(ui, &listing, cfg, &slots, modal);
                }
                Screen::Compare => {
                    if let Some(c) = compare.as_mut() {
                        cmp_out = crate::compare::ui(ui, c, &cmp_info, keymap, hold_scale, modal, maximized);
                    }
                }
                Screen::Viewer => {
                    let d = crate::drawer::show(ui.ctx(), drawer_open, meta.as_deref(), meta_loading, &subtitle);
                    if let Some(tex) = &placeholder {
                        let full = ui.ctx().content_rect();
                        let area = egui::Rect::from_min_max(full.min, egui::pos2(full.max.x - d.width, full.max.y));
                        let sz = tex.resolution_vec2();
                        let k = (area.width() / sz.x).min(area.height() / sz.y);
                        let r = egui::Rect::from_center_size(area.center(), sz * k);
                        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                        ui.ctx().layer_painter(egui::LayerId::background()).image(tex.id(), r, uv, egui::Color32::from_white_alpha(235));
                    }
                    copied = d.toast;
                    close_drawer = d.close;
                    overlay.right_inset = d.width;
                    if bar_alpha > 0.0 {
                        bar_out = crate::videobar::show(ui.ctx(), &vstatus, bar_alpha, d.width, preview_tex.as_ref(), &cur_marks, clip);
                        overlay.bottom_inset = (crate::videobar::BAR_H + crate::videobar::BAR_GAP) * bar_alpha.min(1.0);
                    }
                    if is_video && (vstatus.rate - 1.0).abs() > 0.01 && vstatus.loaded {
                        crate::videobar::rate_badge(ui.ctx(), vstatus.rate, d.width, 1.0 - bar_alpha.min(1.0));
                    }
                    if show_spinner {
                        crate::videobar::spinner(ui.ctx(), d.width, overlay.bottom_inset);
                    }
                    nav_out = crate::navui::show(
                        ui.ctx(),
                        &crate::navui::NavIn { alpha: nav_alpha, right_inset: d.width, bottom_inset: overlay.bottom_inset, can_prev: nav_prev, can_next: nav_next },
                    );
                    if let Some(pos) = viewer_menu.filter(|_| has_current) {
                        let id = viewer_menu_id();
                        let mctx = MenuCtx { slots: &slots, is_dir: false, in_viewer: true, is_video, keymap, picked: cur_picked };
                        let r = egui::Popup::new(id, ui.ctx().clone(), egui::PopupAnchor::Position(pos), egui::LayerId::new(egui::Order::Foreground, id))
                            .kind(egui::PopupKind::Menu)
                            .open_memory(None::<egui::SetOpenCommand>)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .show(|ui| crate::menu::file_menu(ui, &mctx));
                        match r {
                            Some(r) => {
                                if let Some(a) = r.inner {
                                    menu_action = Some(a);
                                    egui::Popup::close_id(ui.ctx(), id);
                                }
                            }
                            None => menu_closed = true,
                        }
                    }
                }
            }
            hud::draw(ui.ctx(), &overlay);
            if let Some(st) = rename.as_mut() {
                rename_out = crate::menu::rename_dialog(ui.ctx(), st);
            }
            if let Some(stats) = &stats {
                settings_out = Some(crate::settings::show(ui.ctx(), cfg, stats, settings_ui));
            }
            if help_open {
                help_out = Some(crate::help::show(ui.ctx(), keymap, help_scope));
            }
        });
        g.egui_state.handle_platform_output(&g.window, out.platform_output);
        let ppp = out.pixels_per_point;
        perf_mark("界面");
        let prims = g.egui_ctx.tessellate(out.shapes, ppp);
        for (id, deltas) in &out.textures_delta.set {
            for delta in deltas {
                g.egui_renderer.update_texture(&gpu.device, &gpu.queue, *id, delta);
            }
        }

        // 对比模式：每格一个视口（物理像素），视图按同步状态计算
        let mut cmp_vps: Vec<[u32; 4]> = Vec::new();
        let mut pending = pending;
        if screen == Screen::Compare
            && let Some(c) = self.compare.as_ref()
        {
            let scr = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32 / ppp, h as f32 / ppp));
            let rects = crate::compare::layout(c.cells.len(), crate::compare::area(scr));
            for (i, r) in rects.iter().enumerate() {
                let Some(rr) = g.cmp.get_mut(i) else { break };
                let x0 = (r.left() * ppp).round().clamp(0.0, w as f32) as u32;
                let y0 = (r.top() * ppp).round().clamp(0.0, h as f32) as u32;
                let x1 = (r.right() * ppp).round().clamp(0.0, w as f32) as u32;
                let y1 = (r.bottom() * ppp).round().clamp(0.0, h as f32) as u32;
                if x1 <= x0 || y1 <= y0 {
                    cmp_vps.push([0, 0, 0, 0]);
                    continue;
                }
                let cell = V2::new((x1 - x0) as f32, (y1 - y0) as f32);
                let (origin, scale) = match rr.image.as_ref() {
                    Some(im) => c.view(cell, V2::new(im.width as f32, im.height as f32)),
                    None => ([0.0, 0.0], 1.0),
                };
                pending |= rr.prepare(
                    &gpu.device,
                    &gpu.queue,
                    &ViewParams { viewport: [cell.x, cell.y], origin, scale, bg: crate::theme::canvas(), checker: [crate::theme::checker_a(), crate::theme::checker_b()], smooth: scale > 1.0 && scale <= crate::view::upscale_max() * 1.001 },
                );
                cmp_vps.push([x0, y0, x1 - x0, y1 - y0]);
            }
        }

        perf_mark("纹理网格");
        let frame = match gpu.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                gpu.resize(w, h);
                g.window.request_redraw();
                // 这一帧没画：纹理释放照做，再丢掉增量（否则调试版会断言）
                for id in &out.textures_delta.free {
                    g.egui_renderer.free_texture(id);
                }
                out.textures_delta.clear();
                return;
            }
            other => {
                log::warn!("get_current_texture: {}", match other {
                    wgpu::CurrentSurfaceTexture::Timeout => "timeout",
                    wgpu::CurrentSurfaceTexture::Occluded => "occluded",
                    _ => "other",
                });
                for id in &out.textures_delta.free {
                    g.egui_renderer.free_texture(id);
                }
                out.textures_delta.clear();
                return;
            }
        };
        let target = frame.texture.create_view(&Default::default());
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let sd = egui_wgpu::ScreenDescriptor { size_in_pixels: [w, h], pixels_per_point: ppp };
        perf_mark("等待取帧");
        let extra = g.egui_renderer.update_buffers(&gpu.device, &gpu.queue, &mut enc, &prims, &sd);
        {
            let mut pass = enc
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("main"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear({
                                let c = crate::theme::canvas();
                                wgpu::Color { r: c[0] as f64, g: c[1] as f64, b: c[2] as f64, a: 1.0 }
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            if screen == Screen::Viewer {
                g.images.draw(&mut pass);
            }
            if screen == Screen::Compare {
                for (r, vp) in g.cmp.iter().zip(&cmp_vps) {
                    if vp[2] == 0 {
                        continue;
                    }
                    pass.set_viewport(vp[0] as f32, vp[1] as f32, vp[2] as f32, vp[3] as f32, 0.0, 1.0);
                    pass.set_scissor_rect(vp[0], vp[1], vp[2], vp[3]);
                    r.draw(&mut pass);
                }
                pass.set_viewport(0.0, 0.0, w as f32, h as f32, 0.0, 1.0);
                pass.set_scissor_rect(0, 0, w, h);
            }
            g.egui_renderer.render(&mut pass, &prims, &sd);
        }
        perf_mark("录制");
        gpu.queue.submit(extra.into_iter().chain([enc.finish()]));
        g.window.pre_present_notify();
        gpu.queue.present(frame);
        perf_mark("提交");
        for id in &out.textures_delta.free {
            g.egui_renderer.free_texture(id);
        }
        out.textures_delta.clear();
        if !g.window.is_visible().unwrap_or(true) {
            g.window.set_visible(true);
        }
        let egui_wants = out
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .is_some_and(|v| v.repaint_delay.is_zero());
        let bar_fading = bar_alpha > 0.0 && bar_alpha < 1.0;
        let nav_fading = nav_alpha > 0.0 && nav_alpha < 1.0;
        if pending || self.zoom_anim.is_some() || egui_wants || bar_fading || nav_fading || nav_out.hovered != self.nav_hover {
            g.window.request_redraw();
        }
        if let Some(t) = copied {
            self.toast(t);
        }
        self.on_video_bar(bar_out);
        self.nav_hover = nav_out.hovered;
        if nav_out.close {
            self.exit_requested = true;
        } else if nav_out.prev {
            self.last_mouse = Instant::now();
            self.go(-1);
        } else if nav_out.next {
            self.last_mouse = Instant::now();
            self.go(1);
        }
        if close_drawer {
            self.toggle_drawer();
        }
        if screen == Screen::Browser {
            self.drive_scrub();
        }
        for a in b_actions {
            self.on_browser_action(a);
        }
        if !cmp_out.is_empty() {
            self.on_compare(cmp_out);
        }
        if menu_closed || menu_action.is_some() {
            self.viewer_menu = None;
        }
        if let (Some(a), Some(p)) = (menu_action, self.current.clone()) {
            self.do_menu(a, p, self.index);
        }
        match rename_out {
            RenameOut::None => {}
            RenameOut::Cancel => {
                self.rename = None;
                self.request_redraw();
            }
            RenameOut::Commit(name) => {
                self.commit_rename(name);
                self.request_redraw();
            }
        }
        if let Some(o) = settings_out {
            self.on_settings(o);
        }
        if let Some(o) = help_out
            && (o.close || o.open_settings)
        {
            self.help_open = false;
            if o.open_settings {
                self.settings_ui.tab = crate::settings::Tab::Keys;
                self.settings_open = true;
            }
            self.request_redraw();
        }
        perf_mark("处理操作");
    }

    fn is_current_shown(&self) -> bool {
        match (&self.current, self.gfx.as_ref().and_then(|g| g.images.current_path())) {
            (Some(c), Some(p)) => c == p,
            _ => false,
        }
    }

    fn hud_info(&self) -> Option<HudInfo> {
        // 全屏且鼠标静止（光标已隐藏）时，HUD 一起隐去，只留画面
        if !self.hud_visible || self.error.is_some() || self.cursor_hidden {
            return None;
        }
        let cur = self.current.as_ref()?;
        let shown_matches = self.is_current_shown();
        let counter = match (self.index, self.files.len()) {
            (Some(i), n) => format!("{}/{}", i + 1, n),
            (None, _) if self.scanning => crate::i18n::tr("扫描中…").into(),
            (None, n) if n > 0 => format!("?/{n}"),
            _ => String::new(),
        };
        let status = if self.debug_visible {
            let img = self.shown.as_ref();
            Some(crate::tf!("{0} · 解码 {1:.0} ms · 内存缓存 {2} · 显存分块 {3}", img.map_or("-", |i| i.format), img.map_or(0.0, |i| i.decode_ms), crate::util::format_size(self.loader.cached_bytes() as u64), self.gfx.as_ref().map_or(0, |g| g.images.resident_tiles())))
        } else {
            None
        };
        Some(HudInfo {
            name: cur.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
            dims: shown_matches.then(|| self.shown.as_ref().map(|i| (i.width(), i.height()))).flatten(),
            size: self.current_size.or(self.shown.as_ref().filter(|_| shown_matches).map(|i| i.file_size)),
            zoom: shown_matches.then_some(self.view.scale),
            counter,
            extra: status,
            picked: self.marks.is_picked(cur),
        })
    }

    // ───────────────────────── 输入 ─────────────────────────

    fn hit_edge(&self) -> Option<ResizeDirection> {
        let g = self.gfx.as_ref()?;
        if g.window.fullscreen().is_some() || g.window.is_maximized() {
            return None;
        }
        let b = (6.0 * g.window.scale_factor()) as f32;
        let w = self.full_win();
        let (l, r, t, bm) = (self.cursor.x < b, self.cursor.x > w.x - b, self.cursor.y < b, self.cursor.y > w.y - b);
        use ResizeDirection::*;
        Some(match (l, r, t, bm) {
            (true, _, true, _) => NorthWest,
            (_, true, true, _) => NorthEast,
            (true, _, _, true) => SouthWest,
            (_, true, _, true) => SouthEast,
            (true, ..) => West,
            (_, true, ..) => East,
            (_, _, true, _) => North,
            (_, _, _, true) => South,
            _ => return None,
        })
    }

    fn pointer_over_ui(&self) -> bool {
        self.gfx.as_ref().is_some_and(|g| g.egui_ctx.is_pointer_over_egui())
    }

    fn set_cursor(&self, icon: CursorIcon) {
        if let Some(g) = &self.gfx {
            g.window.set_cursor(icon);
        }
    }

    fn drag_window(&mut self) {
        self.fit_pending = false;
        if let Some(g) = &self.gfx
            && g.window.fullscreen().is_none()
            && !g.window.is_maximized()
        {
            let _ = g.window.drag_window();
        }
    }

    fn on_left_press(&mut self) {
        if let Some(dir) = self.edge_dir {
            self.fit_pending = false;
            if let Some(g) = &self.gfx {
                let _ = g.window.drag_resize_window(dir);
            }
            return;
        }
        if self.screen != Screen::Viewer || self.modal_open() {
            return;
        }
        if self.gfx.as_ref().is_some_and(|g| egui::Popup::is_any_open(&g.egui_ctx)) {
            return; // 这一下用来关闭右键菜单
        }
        if self.mods.alt_key() {
            self.drag_window();
            return;
        }
        let now = Instant::now();
        if let Some((t, p)) = self.last_press
            && now - t < DOUBLE_CLICK
            && (p.x - self.cursor.x).abs() < 6.0
            && (p.y - self.cursor.y).abs() < 6.0
        {
            self.last_press = None;
            self.on_double_click();
            return;
        }
        self.last_press = Some((now, self.cursor));

        let Some(img) = self.img_size() else {
            self.drag_window();
            return;
        };
        let win = self.win();
        self.zoom_anim = None;
        if self.video.is_some() && !self.view.exceeds(img, win) {
            // 视频：单击暂停 / 播放；按住拖动 = 移动窗口
            self.video_press = Some(self.cursor);
            return;
        }
        if self.view.exceeds(img, win) {
            // 已手动放大：左键拖动 = 自由平移
            self.panning = Some(self.cursor);
            self.set_cursor(CursorIcon::Grabbing);
        } else if self.view.contains(self.cursor, img) && self.view.scale < self.cfg.hold_scale * 0.999 {
            // 长按放大到 1:1，以光标落点为中心
            let restore = self.view;
            self.view = hold_view(&restore, self.cursor, self.cfg.hold_scale, img, win);
            self.hold = Some(Hold { restore });
            self.set_cursor(CursorIcon::Crosshair);
            self.request_redraw();
        } else {
            // 空白处：拖动窗口
            self.drag_window();
        }
    }

    fn on_left_release(&mut self) {
        if self.video_press.take().is_some()
            && let Some(v) = &self.video
        {
            v.toggle();
            self.last_mouse = Instant::now();
            self.request_redraw();
        }
        if let Some(h) = self.hold.take() {
            // 松手瞬间弹回
            self.view = h.restore;
            if self.view.mode == Mode::Fit {
                self.reset_fit();
            }
            self.request_redraw();
        }
        if self.panning.take().is_some() || self.edge_dir.is_none() {
            self.set_cursor(CursorIcon::Default);
        }
    }

    fn on_double_click(&mut self) {
        if let Some(v) = &self.video {
            // PotPlayer 习惯：双击全屏（第一下单击已切换了播放，这里切回来）
            v.toggle();
            self.toggle_fullscreen();
            return;
        }
        // 若第一下触发了长按放大，先复原
        if let Some(h) = self.hold.take() {
            self.view = h.restore;
        }
        if self.view.mode == Mode::Manual {
            self.reset_fit();
        } else {
            // 适应窗口状态下双击：回到浏览模式
            self.back_to_browser();
        }
    }

    fn on_cursor_moved(&mut self, p: V2) {
        if self.nav_alpha(Instant::now()) < 1.0 {
            self.request_redraw(); // 让关闭 / 翻页按钮淡入
        }
        self.last_mouse = Instant::now();
        if self.cursor_hidden
            && let Some(g) = &self.gfx
        {
            g.window.set_cursor_visible(true);
            self.cursor_hidden = false;
            g.window.request_redraw();
        }
        let prev = self.cursor;
        self.cursor = p;
        if self.screen != Screen::Viewer {
            self.update_edge_cursor();
            return;
        }
        if self.video.is_some() {
            if let Some(p0) = self.video_press
                && ((p.x - p0.x).abs() > 5.0 || (p.y - p0.y).abs() > 5.0)
            {
                self.video_press = None;
                self.drag_window();
                return;
            }
            // 控制条显隐跟随鼠标活动
            self.request_redraw();
        }
        let (Some(img), win) = (self.img_size(), self.win()) else {
            self.update_edge_cursor();
            return;
        };
        if let Some(h) = &self.hold {
            self.view = hold_view(&h.restore, p, self.cfg.hold_scale, img, win);
            self.request_redraw();
        } else if self.panning.is_some() {
            self.view.pan(p.x - prev.x, p.y - prev.y, img, win);
            self.panning = Some(p);
            self.request_redraw();
        } else {
            self.update_edge_cursor();
            self.check_drawer_hover();
        }
    }

    fn check_drawer_hover(&mut self) {
        let Some(g) = &self.gfx else { return };
        let edge_ok = g.window.fullscreen().is_some() || g.window.is_maximized();
        let w = self.full_win().x;
        let ppp = g.window.scale_factor() as f32;
        if !self.drawer_open && edge_ok && self.cursor.x >= w - 3.0 && self.hold.is_none() && self.panning.is_none() {
            self.drawer_open = true;
            self.drawer_by_hover = true;
            self.refit_or_clamp();
            self.ensure_meta();
            self.request_redraw();
        } else if self.drawer_open && self.drawer_by_hover && self.cursor.x < w - crate::drawer::WIDTH * ppp - 24.0 {
            self.drawer_open = false;
            self.drawer_by_hover = false;
            self.refit_or_clamp();
            self.request_redraw();
        }
    }

    fn update_edge_cursor(&mut self) {
        let dir = self.hit_edge();
        if dir != self.edge_dir {
            self.edge_dir = dir;
            use ResizeDirection::*;
            self.set_cursor(match dir {
                Some(East | West) => CursorIcon::EwResize,
                Some(North | South) => CursorIcon::NsResize,
                Some(NorthEast | SouthWest) => CursorIcon::NeswResize,
                Some(NorthWest | SouthEast) => CursorIcon::NwseResize,
                None => CursorIcon::Default,
            });
        }
    }

    fn modal_open(&self) -> bool {
        self.settings_open || self.help_open || self.rename.is_some()
    }

    fn on_key(&mut self, el: &ActiveEventLoop, ev: &KeyEvent) {
        let PhysicalKey::Code(code) = ev.physical_key else { return };
        if ev.state != ElementState::Pressed {
            if self.fwd_hold.as_ref().is_some_and(|h| h.code == code) {
                self.finish_fwd_hold(true);
            }
            return;
        }
        let alt = self.mods.alt_key();
        let ctrl = self.mods.control_key();
        if self.modal_open() {
            return; // 对话框自己处理键盘
        }
        let popup = self.gfx.as_ref().is_some_and(|g| egui::Popup::is_any_open(&g.egui_ctx));
        let typing = self.gfx.as_ref().is_some_and(|g| g.egui_ctx.egui_wants_keyboard_input());
        if self.screen == Screen::Compare {
            // 对比模式的按键由界面处理
            if code == KeyCode::F11 {
                self.toggle_fullscreen();
            }
            return;
        }
        if self.screen == Screen::Browser {
            // Ctrl+V 被 egui 当成文字粘贴吃掉了，粘贴文件在这里处理
            if !popup
                && !typing
                && self.dir.is_some()
                && let Some(ch) = crate::keymap::Chord::from_winit(code, ctrl, self.mods.shift_key(), alt)
                && self.keymap.lookup(ch, crate::keymap::B) == Some(crate::keymap::Act::Paste)
                && ctrl
            {
                self.paste();
                return;
            }
            // 浏览模式的按键大多由界面自己处理，这里只管全局键
            match code {
                KeyCode::F11 => self.toggle_fullscreen(),
                KeyCode::Escape if !popup && !typing && self.browser.filter.is_empty() && self.browser.multi.is_empty() => {
                    if self.gfx.as_ref().is_some_and(|g| g.window.fullscreen().is_some()) {
                        self.toggle_fullscreen();
                    } else if self.current.is_some() && self.dir.is_some() && self.cfg.esc_to_browser {
                        // 从看图返回的浏览页再按 Esc：回到刚才那张图
                        if let Some(i) = self.index {
                            self.open_index(i);
                        } else {
                            self.esc_exit(el);
                        }
                    } else {
                        self.esc_exit(el);
                    }
                }
                _ => {}
            }
            return;
        }
        if popup {
            if code == KeyCode::Escape
                && let Some(g) = &self.gfx
            {
                egui::Popup::close_id(&g.egui_ctx, viewer_menu_id());
                self.viewer_menu = None;
                self.request_redraw();
            }
            return;
        }
        let ctx = if self.video.is_some() { crate::keymap::V } else { crate::keymap::I };
        if let Some(ch) = crate::keymap::Chord::from_winit(code, ctrl, self.mods.shift_key(), alt)
            && let Some(act) = self.keymap.lookup(ch, ctx)
        {
            if act == crate::keymap::Act::Fwd5 && self.video.is_some() {
                // 短按松手时 +5 秒；按住超过 250 ms 变成临时 3 倍速（见 about_to_wait）
                if self.fwd_hold.is_none() && !ev.repeat {
                    let st = &self.video_status;
                    self.fwd_hold = Some(FwdHold { code, since: Instant::now(), boosted: false, prev_rate: st.rate, was_paused: st.paused || st.ended });
                }
                return;
            }
            if self.do_act(act, ev.repeat) {
                return;
            }
        }
        // 固定键：1~9 归类、Esc
        match code {
            KeyCode::Digit1
            | KeyCode::Digit2
            | KeyCode::Digit3
            | KeyCode::Digit4
            | KeyCode::Digit5
            | KeyCode::Digit6
            | KeyCode::Digit7
            | KeyCode::Digit8
            | KeyCode::Digit9
                if !alt && !ev.repeat =>
            {
                let slot = code as usize - KeyCode::Digit1 as usize;
                if ctrl {
                    if let Some(d) = self.pick_slot(slot) {
                        self.toast(crate::tf!("归类目录 {0} → {1}", slot + 1, d.display()));
                    }
                } else if let Some(i) = self.index {
                    self.file_to_slot(i, slot, self.mods.shift_key());
                }
            }
            KeyCode::Escape if self.drawer_open => self.toggle_drawer(),
            KeyCode::Escape => {
                if self.gfx.as_ref().is_some_and(|g| g.window.fullscreen().is_some()) {
                    self.toggle_fullscreen();
                } else if self.cfg.esc_to_browser {
                    self.back_to_browser();
                } else {
                    el.exit();
                }
            }
            _ => {}
        }
    }

    /// 浏览页 / 主页按 Esc：先提示，2 秒内再按一次才退出，防止误按直接关掉
    fn esc_exit(&mut self, el: &ActiveEventLoop) {
        if self.exit_armed.is_some_and(|t| t.elapsed() < Duration::from_millis(2000)) {
            el.exit();
        } else {
            self.exit_armed = Some(Instant::now());
            self.toast(crate::i18n::tr("再按一次 Esc 退出"));
        }
    }

    /// 记录“还原”状态下的窗口位置与大小，退出时写入配置
    fn track_window(&mut self) {
        if self.auto_size.is_some() {
            return;
        }
        let Some(g) = &self.gfx else { return };
        let w = &g.window;
        if w.is_maximized() || w.fullscreen().is_some() || w.is_minimized() == Some(true) {
            return;
        }
        let (Ok(pos), size) = (w.outer_position(), w.inner_size()) else { return };
        if size.width < 200 || size.height < 150 {
            return;
        }
        // 贴满整屏的尺寸（无边框窗口最大化时 is_maximized 可能报 false）不当作“还原”尺寸记下
        if let Some(m) = w.current_monitor() {
            let ms = m.size();
            if size.width as f64 >= ms.width as f64 * 0.97 && size.height as f64 >= ms.height as f64 * 0.90 {
                return;
            }
        }
        self.last_normal = Some(WindowState { x: pos.x, y: pos.y, w: size.width, h: size.height, maximized: false });
    }

    fn toggle_fullscreen(&mut self) {
        if let Some(g) = &self.gfx {
            let fs = g.window.fullscreen().is_some();
            g.window.set_fullscreen(if fs { None } else { Some(Fullscreen::Borderless(None)) });
        }
    }
}

fn win_size(gpu: &Gpu) -> V2 {
    V2::new(gpu.config.width as f32, gpu.config.height as f32)
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_none() {
            self.create_window(el);
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, _ev: UserEvent) {
        self.poll_background();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if let Some(g) = self.gfx.as_mut() {
            let r = g.egui_state.on_window_event(&g.window, &event);
            if r.repaint && !matches!(event, WindowEvent::RedrawRequested) {
                g.window.request_redraw();
            }
        }
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::RedrawRequested => self.render(),
            WindowEvent::Resized(size) => {
                if let Some(g) = self.gfx.as_mut() {
                    g.gpu.resize(size.width, size.height);
                }
                self.track_window();
                self.refit_or_clamp();
                self.request_redraw();
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } => self.on_key(el, &event),
            WindowEvent::CursorMoved { position, .. } => self.on_cursor_moved(V2::new(position.x as f32, position.y as f32)),
            WindowEvent::CursorLeft { .. } => {
                if self.hold.is_some() {
                    self.on_left_release();
                }
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => match state {
                ElementState::Pressed if self.pointer_over_ui() && self.edge_dir.is_none() => {}
                ElementState::Pressed => self.on_left_press(),
                ElementState::Released => self.on_left_release(),
            },
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Right, .. }
                if self.screen == Screen::Viewer && !self.pointer_over_ui() && !self.modal_open() =>
            {
                if let Some(g) = &self.gfx
                    && self.current.is_some()
                {
                    let ppp = g.window.scale_factor() as f32;
                    self.viewer_menu = Some(egui::pos2(self.cursor.x / ppp, self.cursor.y / ppp));
                    egui::Popup::open_id(&g.egui_ctx, viewer_menu_id());
                    g.window.request_redraw();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => (p.y / 120.0) as f32,
                };
                if lines != 0.0 && !self.pointer_over_ui() && self.screen == Screen::Viewer && !self.modal_open() {
                    if self.video.is_some() && !self.mods.control_key() {
                        // PotPlayer 习惯：滚轮调音量
                        self.change_volume(0.05 * lines.signum() as f64);
                        self.request_redraw();
                    } else if self.cfg.wheel_zoom || self.mods.control_key() {
                        self.zoom_by(WHEEL_STEP.powf(lines), self.cursor);
                    } else {
                        self.go(if lines > 0.0 { -1 } else { 1 });
                    }
                }
            }
            WindowEvent::HoveredFile(path) => {
                self.drop_hover.get_or_insert_with(Vec::new).push(path);
                self.update_drop_view();
            }
            WindowEvent::HoveredFileCancelled => {
                self.drop_hover = None;
                self.browser.drop = None;
                self.request_redraw();
            }
            WindowEvent::DroppedFile(path) => {
                if self.pending_drop.is_empty() {
                    // 松手那一刻的位置和按键（拖放期间窗口收不到鼠标 / 键盘消息）
                    let (c, s) = crate::shell::mods();
                    let pos = crate::shell::cursor_in(self.hwnd()).or_else(|| (!cfg!(windows)).then_some((self.cursor.x, self.cursor.y)));
                    self.drop_at = (pos, (c || self.mods.control_key(), s || self.mods.shift_key()));
                }
                self.pending_drop.push(path);
                self.drop_hover = None;
                self.browser.drop = None;
            }
            WindowEvent::Moved(_) => {
                self.track_window();
                self.refresh_monitor_icc();
            }
            WindowEvent::ScaleFactorChanged { .. } => self.refresh_monitor_icc(),
            WindowEvent::Focused(true) => {
                self.refresh_monitor_icc();
                // 回到窗口时刷新一次（可能在资源管理器里增删了文件）
                if self.screen == Screen::Browser && self.scan_rx.is_none() && self.drop_hover.is_none() {
                    self.rescan();
                }
            }
            WindowEvent::Focused(false) => {
                self.video_press = None;
                self.finish_fwd_hold(false);
                if self.hold.is_some() || self.panning.is_some() {
                    self.on_left_release();
                }
            }
            _ => {}
        }
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        self.stop_video();
        if let Some(g) = &self.gfx
            && self.auto_size.is_none()
            && let Some(mut w) = self.last_normal
        {
            w.maximized = g.window.is_maximized();
            self.cfg.window = Some(w);
        }
        self.cfg.save();
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.exit_requested {
            el.exit();
            return;
        }
        if self.auto_size.is_some() && self.screen != Screen::Viewer {
            self.leave_auto_size();
        }
        self.tick_animation();
        if !self.pending_drop.is_empty() {
            self.handle_drop();
        }
        self.test_drop_hook();
        let now = Instant::now();
        // 外部拖入悬停中：窗口收不到鼠标移动，定时自己取位置刷新提示
        let drop_at = if self.drop_hover.is_some() {
            self.update_drop_view();
            Some(now + Duration::from_millis(40))
        } else {
            None
        };
        if self.toast.as_ref().is_some_and(|t| t.until <= now) {
            self.toast = None;
            self.request_redraw();
        }
        // 全屏时鼠标静止 1.8s 自动隐藏光标
        let mut hide_at = None;
        if let Some(g) = &self.gfx
            && self.screen == Screen::Viewer
            && g.window.fullscreen().is_some()
            && !self.cursor_hidden
            && self.hold.is_none()
            && !self.drawer_open
        {
            let at = self.last_mouse + Duration::from_millis(1800);
            if at <= now {
                g.window.set_cursor_visible(false);
                self.cursor_hidden = true;
                g.window.request_redraw();
            } else {
                hide_at = Some(at);
            }
        }
        let viewer_loading = self.screen == Screen::Viewer && self.current.is_some() && !self.is_current_shown() && self.error.is_none();
        let loading_at = viewer_loading.then(|| self.loading_since + Duration::from_millis(130)).filter(|t| *t > now);
        if viewer_loading && loading_at.is_none() {
            self.request_redraw();
        }
        let mut hold_at = None;
        if let Some(h) = &self.fwd_hold
            && !h.boosted
        {
            let at = h.since + Duration::from_millis(HOLD_BOOST_MS);
            if at <= now {
                self.boost_fwd_hold();
            } else {
                hold_at = Some(at);
            }
        }
        // 关闭 / 翻页按钮：到点开始淡出
        let nav_at = (self.nav_alpha(now) >= 1.0 && !self.nav_hover)
            .then(|| self.last_mouse + Duration::from_secs_f32(crate::navui::IDLE_S))
            .filter(|t| *t > now);
        if self.nav_alpha(now) > 0.0 && nav_at.is_none() && !self.nav_hover {
            self.request_redraw();
        }
        let deadline = [self.toast.as_ref().map(|t| t.until), self.play.as_ref().map(|p| p.next), hide_at, loading_at, hold_at, nav_at, drop_at]
            .into_iter()
            .flatten()
            .min();
        el.set_control_flow(match deadline {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        });
    }
}
