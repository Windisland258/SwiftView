//! 浏览模式（类 FastStone）：左侧快捷位置 / 收藏 / 文件夹树，顶部路径栏 + 排序 / 搜索 / 缩略图大小，
//! 中间虚拟滚动的缩略图网格（只为可见行布局与请求缩略图，万张图也不卡）。
//! 无参数启动时显示主页（历史记录开着时列出最近的文件夹 / 文件）。

pub mod icons;

use crate::config::Config;
use crate::menu::{self, MenuAction, MenuCtx};
use crate::scan::{DirEntry, FileEntry, SortKey, SortSpec};
use crate::theme::{self as t, font};
use crate::thumbs::ThumbReq;
use egui::{Align, Color32, CornerRadius, Frame, Id, Key, Layout, Margin, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};
use icons::Icon;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const TOP_H: f32 = 48.0;
const SIDE_W: f32 = 240.0;
const GAP: f32 = 6.0;
const PAD: f32 = 8.0;
const LABEL_H: f32 = 24.0;
const MAX_TEXTURES: usize = 480;
/// 视口外预取（建纹理）的最多张数
const NEAR_MAX: usize = 360;


pub struct Listing<'a> {
    pub dir: Option<&'a Path>,
    pub files: &'a [FileEntry],
    pub dirs: &'a [DirEntry],
    pub scanning: bool,
    pub sort: SortSpec,
    /// files / dirs 每次变化都 +1，用于重建过滤后的视图
    pub generation: u64,
    pub maximized: bool,
    pub keymap: &'a crate::keymap::Keymap,
    pub marks: &'a crate::marks::Marks,
}

/// 顶部过滤栏
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    #[default]
    All,
    Images,
    Videos,
    Picks,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::All => crate::i18n::tr("全部"),
            Kind::Images => crate::i18n::tr("图片"),
            Kind::Videos => crate::i18n::tr("视频"),
            Kind::Picks => crate::i18n::tr("精选"),
        }
    }
    fn ok(self, e: &FileEntry, marks: &crate::marks::Marks) -> bool {
        match self {
            Kind::All => true,
            Kind::Images => !crate::video::is_video_path(&e.path),
            Kind::Videos => crate::video::is_video_path(&e.path),
            Kind::Picks => marks.is_picked(&e.path),
        }
    }
}

pub enum BAction {
    Navigate(PathBuf),
    Back,
    Home,
    OpenFile(usize),
    Sort(SortSpec),
    ThumbSize(u32),
    /// 对某个条目执行菜单动作：(动作, 路径, files 中的下标；文件夹为 None)
    Menu(MenuAction, PathBuf, Option<usize>),
    Undo,
    DragWindow,
    Minimize,
    ToggleMaximize,
    Close,
    Settings,
    /// F1 快捷键一览
    Help,
    PickFolder,
    PickFile,
    AddFavorite(PathBuf),
    RemoveFavorite(usize),
    /// 选中项变化（用于提前解码，回车即开）
    Selected(PathBuf),
    Want(Vec<ThumbReq>),
    /// 整个文件夹的后台预热列表
    Warm(Vec<ThumbReq>),
    /// 对一组文件（多选）执行菜单动作
    Batch(MenuAction, Vec<PathBuf>),
    /// 把文件拖到其他软件
    DragOut(Vec<PathBuf>),
    /// 主页“最近”里的文件 / 文件夹
    OpenPath(PathBuf),
    ClearHistory,
}

#[derive(Default)]
struct SelSummary {
    targets: Vec<PathBuf>,
    imgs: usize,
    all_picked: bool,
    size: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum Item {
    Dir(usize),
    File(usize),
}

enum Tex {
    /// (纹理, 最近使用帧, 是否临时低清图)
    Ready(egui::TextureHandle, u64, bool),
    Failed,
}

struct Place {
    label: String,
    path: PathBuf,
    icon: Icon,
}

pub struct Browser {
    pub selected: Option<PathBuf>,
    /// 多选集合（只含文件）；为空时操作对象是 selected
    pub multi: HashSet<PathBuf>,
    /// 多选每次变化 +1（外部改了 multi 也要 +1），用来缓存选区统计
    pub sel_ver: u64,
    /// items 每次重建 +1
    items_ver: u64,
    /// 状态栏汇总缓存：(文件列表代数, 文字)
    status_cache: (u64, String),
    /// 选区统计缓存：(键, 按网格顺序的文件, 图片数, 是否全部已精选, 总大小)
    sel_cache: ((u64, usize, u64, u64), std::rc::Rc<SelSummary>),
    /// Shift 范围选择的起点
    anchor: Option<PathBuf>,
    pub kind: Kind,
    /// 各过滤项的数量：(generation, pick_gen) → [全部, 图片, 视频, 精选]
    counts: ((u64, u64), [usize; 4]),
    pub filter: String,
    focus_search: bool,
    scroll_to_sel: bool,
    reset_scroll: bool,
    textures: HashMap<PathBuf, Tex>,
    /// 视频时长（秒）
    durations: HashMap<PathBuf, f64>,
    frame: u64,
    items: Vec<Item>,
    items_key: (u64, String, Kind, u64),
    cols: usize,
    page_rows: usize,
    last_want: Vec<PathBuf>,
    /// 上次提交预热时的列表键（变了才重新提交）
    warm_key: (u64, String, Kind, u64),
    /// 纹理上限：随可见 + 预取数量调整
    tex_budget: usize,
    history: Vec<PathBuf>,
    last_dir: Option<PathBuf>,
    /// 侧栏目录树：已读到的子文件夹（后台读，机械硬盘唤醒时界面不等）
    tree_children: HashMap<PathBuf, std::sync::Arc<Vec<DirEntry>>>,
    tree_pending: HashSet<PathBuf>,
    tree_tx: crossbeam_channel::Sender<(PathBuf, Vec<DirEntry>)>,
    tree_rx: crossbeam_channel::Receiver<(PathBuf, Vec<DirEntry>)>,
    waker: crate::util::Waker,
    tree_open: HashSet<PathBuf>,
    tree_scroll: bool,
    places: Vec<Place>,
    drives: Vec<PathBuf>,
    logo: Option<egui::TextureHandle>,
    /// 主页“最近”列表（由 App 在历史变化后刷新）
    pub recent: Vec<crate::history::Recent>,
    pub recent_gen: u64,
    /// 悬停扫帧：每个视频 10 段的小图（最近用过的几个视频）
    scrub_frames: HashMap<PathBuf, Vec<Option<egui::TextureHandle>>>,
    scrub_lru: std::collections::VecDeque<PathBuf>,
    /// 本帧鼠标停在哪个视频的第几段（app 据此去取帧）
    pub scrub_want: Option<(PathBuf, usize)>,
    /// 自定义主题的背景图
    backdrop: Option<egui::TextureHandle>,
}

pub const SCRUB_SEGS: usize = 10;

impl Browser {
    pub fn duration(&self, p: &Path) -> Option<f64> {
        self.durations.get(p).copied()
    }

    /// 还没取到的扫帧段，按离 seg 的距离排序
    pub fn scrub_missing(&self, p: &Path, seg: usize) -> Option<usize> {
        let have = self.scrub_frames.get(p);
        (0..SCRUB_SEGS)
            .filter(|i| have.is_none_or(|v| v[*i].is_none()))
            .min_by_key(|i| (*i as isize - seg as isize).unsigned_abs())
    }

    pub fn set_scrub_frame(&mut self, p: &Path, seg: usize, tex: egui::TextureHandle) {
        if !self.scrub_frames.contains_key(p) {
            self.scrub_lru.push_back(p.to_path_buf());
            if self.scrub_lru.len() > 12
                && let Some(old) = self.scrub_lru.pop_front()
            {
                self.scrub_frames.remove(&old);
            }
        }
        let v = self.scrub_frames.entry(p.to_path_buf()).or_insert_with(|| vec![None; SCRUB_SEGS]);
        if seg < SCRUB_SEGS {
            v[seg] = Some(tex);
        }
    }

    pub fn new(waker: crate::util::Waker) -> Self {
        let (tree_tx, tree_rx) = crossbeam_channel::unbounded();
        Self {
            selected: None,
            multi: HashSet::new(),
            sel_ver: 0,
            items_ver: 0,
            status_cache: (u64::MAX, String::new()),
            sel_cache: ((u64::MAX, 0, 0, 0), std::rc::Rc::new(SelSummary::default())),
            anchor: None,
            kind: Kind::All,
            counts: ((u64::MAX, 0), [0; 4]),
            filter: String::new(),
            focus_search: false,
            scroll_to_sel: false,
            reset_scroll: false,
            textures: HashMap::new(),
            durations: HashMap::new(),
            scrub_frames: HashMap::new(),
            scrub_lru: Default::default(),
            scrub_want: None,
            backdrop: None,
            frame: 0,
            items: Vec::new(),
            items_key: (u64::MAX, String::new(), Kind::All, 0),
            cols: 1,
            page_rows: 1,
            last_want: Vec::new(),
            warm_key: (u64::MAX, String::new(), Kind::All, 0),
            tex_budget: MAX_TEXTURES,
            history: Vec::new(),
            last_dir: None,
            tree_children: HashMap::new(),
            tree_pending: HashSet::new(),
            tree_tx,
            tree_rx,
            waker,
            tree_open: HashSet::new(),
            tree_scroll: false,
            places: known_places(),
            drives: drives(),
            logo: None,
            recent: Vec::new(),
            recent_gen: u64::MAX,
        }
    }

    /// 选中并滚动到某个文件（从看图模式返回时）
    pub fn reveal(&mut self, path: Option<PathBuf>) {
        self.selected = path;
        self.scroll_to_sel = true;
    }

    /// 文件夹切换时由 App 调用：记历史、展开树、回到顶部
    pub fn entered(&mut self, from: Option<PathBuf>, to: &Path, record: bool) {
        if record
            && let Some(f) = from
            && f != to
        {
            self.history.push(f);
            if self.history.len() > 64 {
                self.history.remove(0);
            }
        }
        self.filter.clear();
        self.selected = None;
        self.multi.clear();
        self.sel_ver += 1;
        self.anchor = None;
        self.reset_scroll = true;
        self.tree_scroll = true;
        for a in to.ancestors().skip(1) {
            self.tree_open.insert(a.to_path_buf());
        }
    }

    /// 收后台读好的目录树节点；有新的就返回 true（需要重画）
    pub fn poll_tree(&mut self) -> bool {
        let mut any = false;
        while let Ok((p, d)) = self.tree_rx.try_recv() {
            self.tree_pending.remove(&p);
            self.tree_children.insert(p, std::sync::Arc::new(d));
            any = true;
        }
        any
    }

    pub fn back(&mut self) -> Option<PathBuf> {
        self.history.pop()
    }

    pub fn on_thumb(&mut self, ctx: &egui::Context, d: crate::thumbs::ThumbDone) {
        let crate::thumbs::ThumbDone { path, img, provisional, duration, warm } = d;
        if let Some(d) = duration {
            self.durations.insert(path.clone(), d);
        }
        if warm {
            return;
        }
        if provisional && matches!(self.textures.get(&path), Some(Tex::Ready(_, _, false))) {
            return;
        }
        let tex = match img {
            Some(r) => {
                let ci = egui::ColorImage::from_rgba_unmultiplied([r.width as usize, r.height as usize], &r.pixels);
                let opts = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
                Tex::Ready(ctx.load_texture("thumb", ci, opts), self.frame, provisional)
            }
            None => Tex::Failed,
        };
        self.textures.insert(path, tex);
    }

    /// 已加载好的缩略图（看图时大图还没解出来，先拿它放大顶上）
    /// 界面语言变了：丢掉缓存的文字
    pub fn lang_changed(&mut self) {
        self.status_cache.0 = u64::MAX;
        self.sel_ver += 1;
    }

    pub fn thumb_texture(&self, path: &Path) -> Option<egui::TextureHandle> {
        match self.textures.get(path) {
            Some(Tex::Ready(t, _, _)) => Some(t.clone()),
            _ => None,
        }
    }

    pub fn forget_thumb(&mut self, path: &Path) {
        self.textures.remove(path);
    }

    /// 下一帧重新提交缩略图需求（从看图模式回来时）
    pub fn resend_wants(&mut self) {
        self.last_want.clear();
    }

    pub fn set_backdrop(&mut self, tex: Option<egui::TextureHandle>) {
        self.backdrop = tex;
    }

    pub fn clear_thumbs(&mut self) {
        self.textures.clear();
        self.last_want.clear();
        self.warm_key.0 = u64::MAX;
    }

    /// 看图时上一张 / 下一张是否跳过它（跟随浏览页当前的过滤）
    pub fn passes(&self, e: &FileEntry, marks: &crate::marks::Marks) -> bool {
        self.kind.ok(e, marks) && (self.filter.is_empty() || e.name.to_lowercase().contains(&self.filter.to_lowercase()))
    }

    /// 选区统计（按网格顺序的文件、图片数、是否全部精选、总大小）。选区 / 列表 / 精选不变时直接用缓存：
    /// 上万个文件全选时，每帧重新统计会明显拖慢界面
    fn sel_summary(&mut self, l: &Listing) -> std::rc::Rc<SelSummary> {
        let key = (self.sel_ver, self.multi.len(), self.items_ver, l.marks.pick_gen);
        if self.sel_cache.0 != key {
            let targets = self.targets(l);
            let imgs = targets.iter().filter(|p| !crate::video::is_video_path(p)).count();
            let all_picked = !targets.is_empty() && targets.iter().all(|p| l.marks.is_picked(p));
            let size = l.files.iter().filter(|e| self.multi.contains(&e.path)).map(|e| e.size).sum();
            self.sel_cache = (key, std::rc::Rc::new(SelSummary { targets, imgs, all_picked, size }));
        }
        self.sel_cache.1.clone()
    }

    fn rebuild_items(&mut self, l: &Listing) {
        let pg = if self.kind == Kind::Picks { l.marks.pick_gen } else { 0 };
        let key = (l.generation, self.filter.to_lowercase(), self.kind, pg);
        if key == self.items_key {
            return;
        }
        let f = &key.1;
        self.items.clear();
        if self.kind == Kind::All {
            self.items.extend(
                l.dirs.iter().enumerate().filter(|(_, d)| f.is_empty() || d.name.to_lowercase().contains(f.as_str())).map(|(i, _)| Item::Dir(i)),
            );
        }
        let kind = self.kind;
        self.items.extend(
            l.files
                .iter()
                .enumerate()
                .filter(|(_, e)| (f.is_empty() || e.name.to_lowercase().contains(f.as_str())) && kind.ok(e, l.marks))
                .map(|(i, _)| Item::File(i)),
        );
        self.items_key = key;
        self.items_ver += 1;
        // 过滤后看不见的不再算选中
        if !self.multi.is_empty() {
            let visible: HashSet<&Path> = self.items.iter().filter_map(|&it| if let Item::File(i) = it { Some(l.files[i].path.as_path()) } else { None }).collect();
            self.multi.retain(|p| visible.contains(p.as_path()));
            self.sel_ver += 1;
        }
    }

    /// 当前操作对象：多选时按网格顺序返回所选文件，否则返回焦点文件
    fn targets(&self, l: &Listing) -> Vec<PathBuf> {
        if !self.multi.is_empty() {
            return self
                .items
                .iter()
                .filter_map(|&it| if let Item::File(i) = it { Some(&l.files[i].path) } else { None })
                .filter(|p| self.multi.contains(*p))
                .cloned()
                .collect();
        }
        match &self.selected {
            Some(p) if l.files.iter().any(|e| &e.path == p) => vec![p.clone()],
            _ => Vec::new(),
        }
    }

    /// 从 anchor 到 to（网格顺序）之间的所有文件设为多选
    fn select_range(&mut self, l: &Listing, to: usize) {
        let from = self.anchor.as_ref().and_then(|a| self.items.iter().position(|&it| self.item_path(l, it) == a)).unwrap_or(to);
        let (a, b) = (from.min(to), from.max(to));
        self.multi = self.items[a..=b].iter().filter_map(|&it| if let Item::File(i) = it { Some(l.files[i].path.clone()) } else { None }).collect();
        self.sel_ver += 1;
    }

    fn counts(&mut self, l: &Listing) -> [usize; 4] {
        let key = (l.generation, l.marks.pick_gen);
        if self.counts.0 != key {
            let videos = l.files.iter().filter(|e| crate::video::is_video_path(&e.path)).count();
            let picks = if l.marks.pick_count() == 0 { 0 } else { l.files.iter().filter(|e| l.marks.is_picked(&e.path)).count() };
            self.counts = (key, [l.files.len() + l.dirs.len(), l.files.len() - videos, videos, picks]);
        }
        self.counts.1
    }

    fn item_path<'a>(&self, l: &'a Listing, it: Item) -> &'a Path {
        match it {
            Item::Dir(i) => &l.dirs[i].path,
            Item::File(i) => &l.files[i].path,
        }
    }

    fn sel_pos(&self, l: &Listing) -> Option<usize> {
        let s = self.selected.as_ref()?;
        self.items.iter().position(|&it| self.item_path(l, it) == s)
    }

    pub fn ui(&mut self, root: &mut Ui, l: &Listing, cfg: &Config, slots: &[Option<String>; 9], modal: bool) -> Vec<BAction> {
        let ctx = &root.ctx().clone();
        self.frame += 1;
        self.scrub_want = None;
        let mut out = Vec::new();
        if let Some(tex) = self.backdrop.as_ref().filter(|_| t::palette().backdrop) {
            // 背景图铺满窗口（cover），再盖一层主题底色调节明暗，保证文字可读
            let full = ctx.content_rect();
            let sz = tex.resolution_vec2();
            let k = (full.width() / sz.x).max(full.height() / sz.y);
            let r = Rect::from_center_size(full.center(), sz * k);
            let p = ctx.layer_painter(egui::LayerId::background());
            p.image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            p.rect_filled(full, 0.0, t::with_alpha(t::bg_solid(), cfg.backdrop_dim.clamp(0.0, 0.9)));
        }
        if self.last_dir.as_deref() != l.dir {
            self.last_dir = l.dir.map(Path::to_path_buf);
            self.items_key.0 = u64::MAX;
        }
        self.rebuild_items(l);

        self.top_bar(root, l, cfg, &mut out);
        self.status_bar(root, l);
        self.side_panel(root, l, cfg, &mut out);
        egui::CentralPanel::default().frame(Frame::new().fill(t::bg()).inner_margin(Margin { left: 14, right: 8, top: 10, bottom: 0 })).show(root, |ui| {
            match l.dir {
                None => self.home(ui, cfg, &mut out),
                Some(_) => {
                    self.filter_bar(ui, l, &mut out);
                    self.grid(ui, l, cfg, slots, &mut out)
                }
            }
        });
        if !modal && !ctx.egui_wants_keyboard_input() && !egui::Popup::is_any_open(ctx) {
            self.keys(ctx, l, cfg, &mut out);
        } else if ctx.input(|i| i.key_pressed(Key::Escape)) && ctx.memory(|m| m.focused().is_some()) {
            // 搜索框里按 Esc：清空并退出输入
            self.filter.clear();
            ctx.memory_mut(|m| m.surrender_focus(Id::unique("search")));
        }
        self.gc_textures();
        out
    }

    // ───────────────────────── 顶栏 ─────────────────────────

    fn top_bar(&mut self, root: &mut Ui, l: &Listing, cfg: &Config, out: &mut Vec<BAction>) {
        egui::Panel::top("b-top")
            .exact_size(TOP_H)
            .frame(Frame::new().fill(t::side()).inner_margin(Margin { left: 10, right: 0, top: 0, bottom: 0 }).stroke(egui::Stroke::NONE))
            .show_separator_line(false)
            .show(root, |ui| {
                let full = ui.max_rect();
                // 空白处拖动窗口、双击最大化（无边框窗口）
                let drag = ui.interact(full, Id::unique("titlebar-drag"), Sense::click_and_drag());
                if drag.drag_started() {
                    out.push(BAction::DragWindow);
                }
                if drag.double_clicked() {
                    out.push(BAction::ToggleMaximize);
                }
                ui.painter().hline(full.x_range(), full.bottom() - 0.5, t::hairline());
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let b = vec2(32.0, 32.0);
                    ui.add_enabled_ui(!self.history.is_empty(), |ui| {
                        if icons::button(ui, Icon::Back, b, crate::i18n::tr("后退  Alt+←"), false).clicked() {
                            out.push(BAction::Back);
                        }
                    });
                    let parent = l.dir.and_then(Path::parent);
                    ui.add_enabled_ui(l.dir.is_some(), |ui| {
                        if icons::button(ui, Icon::Up, b, crate::i18n::tr("上一级  Backspace"), false).clicked() {
                            out.push(parent.map_or(BAction::Home, |p| BAction::Navigate(p.to_path_buf())));
                        }
                    });
                    ui.add_space(8.0);
                    self.breadcrumb(ui, l, out);

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let wb = vec2(46.0, TOP_H);
                        if icons::button(ui, Icon::Close, wb, "", true).clicked() {
                            out.push(BAction::Close);
                        }
                        let mi = if l.maximized { Icon::Restore } else { Icon::Max };
                        if icons::button(ui, mi, wb, "", false).clicked() {
                            out.push(BAction::ToggleMaximize);
                        }
                        if icons::button(ui, Icon::Min, wb, "", false).clicked() {
                            out.push(BAction::Minimize);
                        }
                        ui.add_space(10.0);
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if icons::button(ui, Icon::Gear, b, crate::i18n::tr("设置  Ctrl+,"), false).clicked() {
                            out.push(BAction::Settings);
                        }
                        if l.dir.is_some() {
                            self.sort_and_size(ui, l, cfg, out);
                            self.search_box(ui);
                        }
                    });
                });
            });
    }

    fn breadcrumb(&mut self, ui: &mut Ui, l: &Listing, out: &mut Vec<BAction>) {
        let Some(dir) = l.dir else {
            ui.label(RichText::new(crate::i18n::tr("主页")).font(font(14.0)).color(t::text()));
            return;
        };
        let parts: Vec<&Path> = {
            let mut v: Vec<&Path> = dir.ancestors().collect();
            v.reverse();
            v
        };
        let skip = parts.len().saturating_sub(4);
        if skip > 0 {
            ui.label(RichText::new("…").font(font(13.5)).color(t::text3()));
            chevron(ui);
        }
        for (i, p) in parts.iter().enumerate().skip(skip) {
            let last = i + 1 == parts.len();
            let name = display_name(p);
            let color = if last { t::text() } else { t::text2() };
            let r = ui.add(egui::Button::new(RichText::new(name).font(font(13.5)).color(color)).frame(false).min_size(vec2(0.0, 28.0)));
            let r = r.on_hover_text(p.display().to_string());
            if r.clicked() && !last {
                out.push(BAction::Navigate(p.to_path_buf()));
            }
            if !last {
                chevron(ui);
            }
        }
    }

    fn sort_and_size(&mut self, ui: &mut Ui, l: &Listing, cfg: &Config, out: &mut Vec<BAction>) {
        // 缩略图大小
        let mut size = cfg.thumb_size as f32;
        let s = ui
            .scope(|ui| {
                t::slider_style(ui);
                ui.add_sized([96.0, 20.0], egui::Slider::new(&mut size, 96.0..=320.0).show_value(false).trailing_fill(true))
            })
            .inner
            .on_hover_text(crate::i18n::tr("缩略图大小  Ctrl+滚轮"));
        if s.changed() {
            out.push(BAction::ThumbSize(size.round() as u32));
        }
        paint_icon(ui, Icon::Grid, 16.0, t::text3());
        ui.add_space(10.0);
        // 升降序
        let ic = if l.sort.ascending { Icon::SortAsc } else { Icon::SortDesc };
        if icons::button(ui, ic, vec2(30.0, 30.0), if l.sort.ascending { crate::i18n::tr("升序") } else { crate::i18n::tr("降序") }, false).clicked() {
            out.push(BAction::Sort(SortSpec { ascending: !l.sort.ascending, ..l.sort }));
        }
        let name = |k: SortKey| match k {
            SortKey::Name => crate::i18n::tr("名称"),
            SortKey::Modified => crate::i18n::tr("修改时间"),
            SortKey::Created => crate::i18n::tr("创建时间"),
            SortKey::Size => crate::i18n::tr("文件大小"),
        };
        egui::ComboBox::from_id_salt("sort")
            .selected_text(RichText::new(name(l.sort.key)).font(font(13.0)))
            .width(96.0)
            .show_ui(ui, |ui| {
                for k in [SortKey::Name, SortKey::Modified, SortKey::Created, SortKey::Size] {
                    if ui.selectable_label(l.sort.key == k, RichText::new(name(k)).font(font(13.0))).clicked() && l.sort.key != k {
                        // 名称默认升序，时间 / 大小默认降序
                        out.push(BAction::Sort(SortSpec { key: k, ascending: k == SortKey::Name }));
                    }
                }
            });
        ui.add_space(8.0);
    }

    fn search_box(&mut self, ui: &mut Ui) {
        let id = Id::unique("search");
        let te = egui::TextEdit::singleline(&mut self.filter)
            .id(id)
            .hint_text(RichText::new(crate::i18n::tr("搜索文件名  Ctrl+F")).color(t::text3()))
            .font(font(13.0))
            .desired_width(190.0)
            .margin(vec2(28.0, 6.0));
        let r = ui.add(te);
        paint_icon_at(ui, Rect::from_center_size(pos2(r.rect.left() + 15.0, r.rect.center().y), Vec2::splat(14.0)), Icon::Search, t::text3());
        if self.focus_search {
            self.focus_search = false;
            r.request_focus();
        }
    }

    // ───────────────────────── 侧栏 ─────────────────────────

    fn side_panel(&mut self, root: &mut Ui, l: &Listing, cfg: &Config, out: &mut Vec<BAction>) {
        egui::Panel::left("b-side")
            .exact_size(SIDE_W)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(t::side()).inner_margin(Margin { left: 10, right: 6, top: 10, bottom: 10 }))
            .show(root, |ui| {
                ui.painter().vline(ui.max_rect().right() + 6.0, ui.max_rect().y_range(), t::hairline());
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    section(ui, crate::i18n::tr("快速访问"), None);
                    if row(ui, Icon::Grid, crate::i18n::tr("主页"), l.dir.is_none(), 0.0).clicked() {
                        out.push(BAction::Home);
                    }
                    for p in &self.places {
                        if row(ui, p.icon, &p.label, l.dir == Some(p.path.as_path()), 0.0).on_hover_text(p.path.display().to_string()).clicked() {
                            out.push(BAction::Navigate(p.path.clone()));
                        }
                    }
                    ui.add_space(10.0);
                    let add = section(ui, crate::i18n::tr("收藏"), l.dir.map(|_| crate::i18n::tr("收藏当前文件夹")));
                    if add && let Some(d) = l.dir {
                        out.push(BAction::AddFavorite(d.to_path_buf()));
                    }
                    if cfg.favorites.is_empty() {
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.add_space(10.0);
                            ui.label(RichText::new(crate::i18n::tr("右键文件夹 → 加入收藏")).font(font(12.0)).color(t::text3()));
                        });
                    }
                    for (i, f) in cfg.favorites.iter().enumerate() {
                        let p = Path::new(f);
                        let r = row(ui, Icon::Star, &display_name(p), l.dir == Some(p), 0.0).on_hover_text(f);
                        if r.clicked() {
                            out.push(BAction::Navigate(p.to_path_buf()));
                        }
                        r.context_menu(|ui| {
                            if ui.button(RichText::new(crate::i18n::tr("移除收藏")).font(font(13.0))).clicked() {
                                out.push(BAction::RemoveFavorite(i));
                            }
                        });
                    }
                    ui.add_space(10.0);
                    section(ui, crate::i18n::tr("此电脑"), None);
                    let drives = self.drives.clone();
                    for d in drives {
                        self.tree_node(ui, l, &d, &drive_label(&d), Icon::Drive, 0, out);
                    }
                });
            });
    }

    #[allow(clippy::too_many_arguments)]
    fn tree_node(&mut self, ui: &mut Ui, l: &Listing, path: &Path, label: &str, icon: Icon, depth: usize, out: &mut Vec<BAction>) {
        let open = self.tree_open.contains(path);
        let indent = depth as f32 * 14.0;
        let current = l.dir == Some(path);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
        if current || resp.hovered() {
            ui.painter().rect_filled(rect, t::r_sm(), if current { t::with_alpha(t::accent(), 0.16) } else { t::fill_hover() });
        }
        // 展开箭头
        let arrow = Rect::from_center_size(pos2(rect.left() + indent + 11.0, rect.center().y), Vec2::splat(12.0));
        let arrow_resp = ui.interact(arrow.expand(4.0), resp.id.with("arrow"), Sense::click());
        icons::paint(ui.painter(), arrow, if open { Icon::ChevronDown } else { Icon::Chevron }, if arrow_resp.hovered() { t::text() } else { t::text3() });
        let ic = Rect::from_center_size(pos2(rect.left() + indent + 30.0, rect.center().y), Vec2::splat(15.0));
        if icon == Icon::Drive {
            icons::paint(ui.painter(), ic, icon, t::text2());
        } else {
            icons::folder(ui.painter(), ic, 0.9);
        }
        let color = if current { t::text() } else { t::text2() };
        let galley = ui.painter().layout_job(single_line(label, 13.0, color, rect.right() - (ic.right() + 8.0) - 4.0));
        ui.painter().galley(pos2(ic.right() + 8.0, rect.center().y - galley.size().y / 2.0), galley, color);
        if current && self.tree_scroll {
            self.tree_scroll = false;
            ui.scroll_to_rect(rect, Some(Align::Center));
        }
        if arrow_resp.clicked() {
            if open {
                self.tree_open.remove(path);
            } else {
                self.tree_open.insert(path.to_path_buf());
            }
        } else if resp.clicked() {
            out.push(BAction::Navigate(path.to_path_buf()));
        }
        resp.context_menu(|ui| {
            if ui.button(RichText::new(crate::i18n::tr("加入收藏")).font(font(13.0))).clicked() {
                out.push(BAction::AddFavorite(path.to_path_buf()));
            }
            if ui.button(RichText::new(crate::i18n::tr("在资源管理器中显示")).font(font(13.0))).clicked() {
                menu::reveal(path);
            }
        });
        if open {
            match self.tree_children.get(path).cloned() {
                Some(kids) => {
                    for k in kids.iter() {
                        self.tree_node(ui, l, &k.path, &k.name, Icon::Grid, depth + 1, out);
                    }
                }
                None => {
                    if self.tree_pending.insert(path.to_path_buf()) {
                        let (p, tx, waker) = (path.to_path_buf(), self.tree_tx.clone(), self.waker.clone());
                        std::thread::spawn(move || {
                            let mut d = crate::scan::enumerate_dir(&p).map(|(_, d)| d).unwrap_or_default();
                            d.sort_unstable_by(|a, b| crate::scan::natural_cmp(&a.name, &b.name));
                            let _ = tx.send((p, d));
                            waker.wake();
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.add_space(indent + 44.0);
                        ui.label(RichText::new(crate::i18n::tr("读取中…")).font(font(12.0)).color(t::text3()));
                    });
                }
            }
        }
    }

    // ───────────────────────── 过滤栏 ─────────────────────────

    fn filter_bar(&mut self, ui: &mut Ui, l: &Listing, out: &mut Vec<BAction>) {
        let counts = self.counts(l);
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        let p = ui.painter().clone();
        // 分段控件
        let mut x = bar.left();
        let seg_h = 28.0;
        let y = bar.center().y;
        let kinds = [Kind::All, Kind::Images, Kind::Videos, Kind::Picks];
        let mut segs = Vec::new();
        for (k, n) in kinds.iter().zip(counts) {
            if *k == Kind::Videos && n == 0 && self.kind != Kind::Videos {
                continue; // 没有视频的文件夹不显示“视频”
            }
            let label = p.layout_no_wrap(k.label().to_string(), font(12.5), t::text());
            let num = p.layout_no_wrap(n.to_string(), font(11.5), t::text3());
            let icon_w = if *k == Kind::Picks { 14.0 } else { 0.0 };
            let w = icon_w + label.size().x + 6.0 + num.size().x + 22.0;
            segs.push((*k, Rect::from_min_size(pos2(x, y - seg_h / 2.0), vec2(w, seg_h)), label, num, icon_w));
            x += w + 2.0;
        }
        let outer = Rect::from_min_max(pos2(bar.left() - 3.0, y - seg_h / 2.0 - 3.0), pos2(x + 1.0, y + seg_h / 2.0 + 3.0));
        p.rect(outer, t::r_md(), t::fill_soft(), t::hairline(), egui::StrokeKind::Inside);
        for (k, r, label, num, icon_w) in segs {
            let resp = ui.interact(r, Id::unique(("kind", k as u8)), Sense::click());
            let on = self.kind == k;
            if on {
                p.rect_filled(r, t::r_sm(), t::with_alpha(t::accent(), 0.18));
            } else if resp.hovered() {
                p.rect_filled(r, t::r_sm(), t::fill_hover());
            }
            let mut tx = r.left() + 11.0;
            if icon_w > 0.0 {
                icons::flag(&p, pos2(tx + 5.0, y), 13.0, if on || counts[3] > 0 { icons::PICK } else { t::text3() });
                tx += icon_w;
            }
            let lc = if on { t::text() } else { t::text2() };
            p.galley_with_override_text_color(pos2(tx, y - label.size().y / 2.0), label.clone(), lc);
            tx += label.size().x + 6.0;
            p.galley_with_override_text_color(pos2(tx, y - num.size().y / 2.0 + 0.5), num, if on { t::accent() } else { t::text3() });
            if resp.clicked() && !on {
                self.kind = k;
                self.reset_scroll = true;
            }
        }
        // 右侧：多选时显示操作，否则显示提示
        let right = Rect::from_min_max(pos2(x + 16.0, bar.top()), bar.max);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(right).layout(Layout::right_to_left(Align::Center)));
        child.spacing_mut().item_spacing.x = 6.0;
        if self.multi.is_empty() {
            child.label(RichText::new(crate::i18n::tr("Ctrl / Shift 单击多选  ·  拖到其他软件即可导入")).font(font(12.0)).color(t::text3()));
        } else {
            let sum = self.sel_summary(l);
            let targets = &sum.targets;
            let n = targets.len();
            let imgs = sum.imgs;
            let small = |text: &str| egui::Button::new(RichText::new(text).font(font(12.5))).corner_radius(t::r_sm()).min_size(vec2(0.0, 26.0));
            if child.add(small(crate::i18n::tr("取消选择"))).on_hover_text("Esc").clicked() {
                self.multi.clear();
                self.sel_ver += 1;
            }
            let all_picked = sum.all_picked;
            if child.add(small(if all_picked { crate::i18n::tr("取消精选") } else { crate::i18n::tr("精选§动作") })).on_hover_text(l.keymap.hint(crate::keymap::Act::Pick)).clicked() {
                out.push(BAction::Batch(MenuAction::Pick, targets.clone()));
            }
            let cmp = egui::Button::new(RichText::new(crate::i18n::tr("对比")).font(font(12.5)).color(t::on_accent())).fill(t::accent()).corner_radius(t::r_sm()).min_size(vec2(0.0, 26.0));
            let ok = (2..=4).contains(&imgs);
            let tip = if ok { crate::tf!("并排对比  {0}", l.keymap.hint(crate::keymap::Act::Compare)) } else { crate::i18n::tr("选 2~4 张图片才能对比").into() };
            if child.add_enabled(ok, cmp).on_hover_text(tip).on_disabled_hover_text(crate::i18n::tr("选 2~4 张图片才能对比")).clicked() {
                out.push(BAction::Batch(MenuAction::Compare, targets.clone()));
            }
            child.add_space(4.0);
            child.label(RichText::new(crate::tf!("已选 {0} 项", n)).font(font(12.5)).color(t::text()));
        }
        ui.add_space(6.0);
    }

    // ───────────────────────── 网格 ─────────────────────────

    fn grid(&mut self, ui: &mut Ui, l: &Listing, cfg: &Config, slots: &[Option<String>; 9], out: &mut Vec<BAction>) {
        if self.items.is_empty() {
            ui.centered_and_justified(|ui| {
                let msg = if l.scanning {
                    crate::i18n::tr("正在读取…")
                } else if !self.filter.is_empty() {
                    crate::i18n::tr("没有匹配的文件")
                } else if self.kind == Kind::Picks {
                    crate::i18n::tr("这里还没有精选的文件 · 选中后按 P 精选")
                } else if self.kind != Kind::All {
                    crate::i18n::tr("没有这类文件")
                } else {
                    crate::i18n::tr("这个文件夹里没有图片")
                };
                ui.label(RichText::new(msg).font(font(14.0)).color(t::text3()));
            });
            if !self.last_want.is_empty() {
                self.last_want.clear();
                out.push(BAction::Want(Vec::new()));
            }
            return;
        }
        let ts = cfg.thumb_size as f32;
        let avail_w = ui.available_width() - 6.0;
        let min_cell = ts + PAD * 2.0;
        let cols = (((avail_w + GAP) / (min_cell + GAP)).floor() as usize).max(1);
        let cell_w = (avail_w - GAP * (cols as f32 - 1.0)) / cols as f32;
        let cell_h = ts + PAD * 2.0 + LABEL_H;
        let row_h = cell_h + GAP;
        let rows = self.items.len().div_ceil(cols);
        self.cols = cols;
        self.page_rows = ((ui.available_height() / row_h).floor() as usize).max(1);

        let mut sa = egui::ScrollArea::vertical().id_salt("grid").auto_shrink([false, false]);
        if self.reset_scroll {
            self.reset_scroll = false;
            sa = sa.vertical_scroll_offset(0.0);
        }
        // Ctrl+滚轮调整缩略图大小
        if ui.rect_contains_pointer(ui.max_rect()) {
            // egui 把 Ctrl+滚轮转换成 zoom_delta
            let z = ui.input(|i| i.zoom_delta());
            if z != 1.0 {
                let ns = (ts * z.powf(1.5)).clamp(96.0, 320.0).round() as u32;
                if ns != cfg.thumb_size {
                    out.push(BAction::ThumbSize(ns));
                }
            }
        }
        let sel = self.sel_pos(l);
        let mut want: Vec<ThumbReq> = Vec::new();
        let mut want_far: Vec<ThumbReq> = Vec::new();
        let ppp = ui.ctx().pixels_per_point();
        sa.show_viewport(ui, |ui, vp| {
            ui.set_height(rows as f32 * row_h);
            let origin = ui.max_rect().min;
            let r0 = (vp.min.y / row_h).floor().max(0.0) as usize;
            let r1 = ((vp.max.y / row_h).ceil() as usize).min(rows);
            if self.scroll_to_sel {
                self.scroll_to_sel = false;
                if let Some(p) = sel {
                    let r = p / cols;
                    let rect = Rect::from_min_size(origin + vec2(0.0, r as f32 * row_h), vec2(10.0, cell_h));
                    ui.scroll_to_rect(rect, None);
                }
            }
            for r in r0..r1 {
                for c in 0..cols {
                    let k = r * cols + c;
                    let Some(&it) = self.items.get(k) else { break };
                    let rect = Rect::from_min_size(origin + vec2(c as f32 * (cell_w + GAP), r as f32 * row_h), vec2(cell_w, cell_h));
                    self.cell(ui, l, it, rect, ts, Some(k) == sel, slots, out);
                    if let Item::File(i) = it
                        && self.needs_thumb(&l.files[i].path)
                    {
                        want.push(req(&l.files[i], false));
                    }
                }
            }
            // 预取视口上下各最多两屏（总数有上限，避免小缩略图 + 大屏时纹理过多）
            let visible = (r1 - r0).max(1) * cols;
            let span = ((r1 - r0).max(1) * 2).min((NEAR_MAX / (2 * cols)).max(1));
            let mut near = 0;
            for r in (r1..(r1 + span).min(rows)).chain((r0.saturating_sub(span)..r0).rev()) {
                for c in 0..cols {
                    if let Some(&Item::File(i)) = self.items.get(r * cols + c) {
                        near += 1;
                        let p = &l.files[i].path;
                        // 预取范围内的纹理也算“在用”，不被回收
                        if let Some(Tex::Ready(_, used, _)) = self.textures.get_mut(p) {
                            *used = self.frame;
                        }
                        if self.needs_thumb(p) {
                            want_far.push(req(&l.files[i], false));
                        }
                    }
                }
            }
            self.tex_budget = MAX_TEXTURES.max((visible + near) * 4 / 3 + 64);
        });
        let _ = ppp;
        want.extend(want_far);
        // 整个文件夹在后台预热进磁盘缓存（不回传图像），之后滚到哪都是现成的。列表变了才重排一次
        if self.warm_key != self.items_key {
            self.warm_key = self.items_key.clone();
            let all: Vec<ThumbReq> = self
                .items
                .iter()
                .filter_map(|&it| if let Item::File(i) = it { Some(&l.files[i]) } else { None })
                .filter(|e| self.needs_thumb(&e.path))
                .map(|e| req(e, true))
                .collect();
            out.push(BAction::Warm(all));
        }
        if !want.iter().map(|r| &r.path).eq(self.last_want.iter()) {
            self.last_want = want.iter().map(|r| r.path.clone()).collect();
            out.push(BAction::Want(want));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn cell(&mut self, ui: &mut Ui, l: &Listing, it: Item, rect: Rect, ts: f32, selected: bool, slots: &[Option<String>; 9], out: &mut Vec<BAction>) {
        let path = self.item_path(l, it).to_path_buf();
        let resp = ui.interact(rect, Id::unique(("cell", &path)), Sense::click_and_drag());
        let p = ui.painter();
        let in_multi = !self.multi.is_empty() && self.multi.contains(&path);
        if in_multi || (selected && self.multi.is_empty()) {
            p.rect_filled(rect, t::r_md(), t::with_alpha(t::accent(), 0.14));
            p.rect_stroke(rect.shrink(0.5), t::r_md(), egui::Stroke::new(1.5, t::with_alpha(t::accent(), 0.85)), egui::StrokeKind::Inside);
        } else if selected {
            // 多选时的键盘焦点：只描一圈淡边
            p.rect_stroke(rect.shrink(0.5), t::r_md(), egui::Stroke::new(1.0, t::with_alpha(t::accent(), 0.5)), egui::StrokeKind::Inside);
        } else if resp.hovered() {
            p.rect_filled(rect, t::r_md(), t::fill_hover());
        }
        let area = Rect::from_min_size(rect.min + vec2(PAD, PAD), vec2(rect.width() - PAD * 2.0, ts));
        let (name, sub) = match it {
            Item::Dir(i) => {
                icons::folder(p, area.shrink(ts * 0.2), 1.0);
                (&*l.dirs[i].name, None)
            }
            Item::File(i) => {
                let e = &l.files[i];
                let video = crate::video::is_video_path(&e.path);
                let img_rect = match self.textures.get_mut(&e.path) {
                    Some(Tex::Ready(tex, used, _)) => {
                        *used = self.frame;
                        let sz = tex.resolution_vec2();
                        let k = (area.width() / sz.x).min(area.height() / sz.y);
                        let r = Rect::from_center_size(area.center(), sz * k);
                        egui::Image::new((tex.id(), sz)).corner_radius(CornerRadius::same(4)).paint_at(ui, r);
                        r
                    }
                    Some(Tex::Failed) if video => {
                        let r = Rect::from_center_size(area.center(), vec2(area.width() * 0.86, area.width() * 0.86 * 9.0 / 16.0));
                        p.rect_filled(r, CornerRadius::same(4), t::fill_hover());
                        r
                    }
                    Some(Tex::Failed) => {
                        let ic = Rect::from_center_size(area.center(), Vec2::splat(ts * 0.22));
                        icons::paint(p, ic, Icon::Picture, t::text3());
                        ic
                    }
                    None => {
                        let r = Rect::from_center_size(area.center(), area.size() * 0.86);
                        p.rect_filled(r, CornerRadius::same(4), t::fill_soft());
                        r
                    }
                };
                // 悬停扫帧：按鼠标横向位置分 10 段，显示对应时间点的画面
                let mut scrub_t = None;
                if video
                    && let Some(d) = self.durations.get(&e.path).copied()
                    && let Some(hp) = resp.hover_pos()
                    && img_rect.width() > 40.0
                {
                    let f = ((hp.x - img_rect.left()) / img_rect.width()).clamp(0.0, 0.999);
                    let seg = (f * SCRUB_SEGS as f32) as usize;
                    self.scrub_want = Some((e.path.clone(), seg));
                    scrub_t = Some((seg, d));
                    let frames = self.scrub_frames.get(&e.path);
                    // 这一段还没取到时，先显示最近一段已有的画面
                    let tex = frames.and_then(|v| {
                        (0..SCRUB_SEGS).filter(|i| v[*i].is_some()).min_by_key(|i| (*i as isize - seg as isize).unsigned_abs()).and_then(|i| v[i].clone())
                    });
                    if let Some(tex) = tex {
                        let sz = tex.resolution_vec2();
                        let k = (area.width() / sz.x).min(area.height() / sz.y);
                        let r = Rect::from_center_size(area.center(), sz * k);
                        p.rect_filled(img_rect, CornerRadius::same(4), t::bg_solid());
                        egui::Image::new((tex.id(), sz)).corner_radius(CornerRadius::same(4)).paint_at(ui, r);
                    }
                    // 底部进度条：分段刻度 + 当前段
                    let bar = Rect::from_min_max(pos2(img_rect.left() + 4.0, img_rect.bottom() - 6.0), pos2(img_rect.right() - 4.0, img_rect.bottom() - 3.0));
                    p.rect_filled(bar, CornerRadius::same(2), egui::Color32::from_black_alpha(150));
                    let w = bar.width() / SCRUB_SEGS as f32;
                    let cur = Rect::from_min_size(pos2(bar.left() + w * seg as f32, bar.top()), vec2(w, bar.height()));
                    p.rect_filled(cur, CornerRadius::same(2), t::accent());
                }
                if video {
                    if scrub_t.is_none() {
                        play_badge(p, img_rect.center(), (ts * 0.11).clamp(11.0, 20.0));
                    }
                    if let Some(d) = self.durations.get(&e.path)
                        && img_rect.width() > 70.0
                    {
                        let shown = scrub_t.map_or(*d, |(seg, d)| (seg as f64 + 0.5) / SCRUB_SEGS as f64 * d);
                        let g = p.layout_no_wrap(crate::video::format_time(shown), font(10.5), egui::Color32::from_white_alpha(235));
                        let pad = vec2(5.0, 1.5);
                        let lift = if scrub_t.is_some() { 11.0 } else { 4.0 };
                        let br = Rect::from_min_size(img_rect.max - g.size() - pad * 2.0 - vec2(4.0, lift), g.size() + pad * 2.0);
                        p.rect_filled(br, CornerRadius::same(4), egui::Color32::from_rgba_unmultiplied(8, 8, 10, 190));
                        p.galley(br.min + pad, g, egui::Color32::WHITE);
                    }
                }
                // 精选小旗（左上）与多选勾（右上）
                let badge = (ts * 0.065).clamp(8.0, 11.0);
                if l.marks.is_picked(&e.path) {
                    icons::flag_badge(p, img_rect.left_top() + vec2(badge + 4.0, badge + 4.0), badge);
                }
                if in_multi || (!self.multi.is_empty() && resp.hovered()) {
                    icons::check_badge(p, pos2(img_rect.right() - badge - 4.0, img_rect.top() + badge + 4.0), badge, in_multi);
                }
                (&*e.name, Some(e.size))
            }
        };
        let _ = sub;
        let color = if selected { t::text() } else { t::text2() };
        let job = single_line(name, 12.5, color, rect.width() - 14.0);
        let galley = ui.painter().layout_job(job);
        let gp = pos2(rect.center().x - galley.size().x / 2.0, area.bottom() + (LABEL_H + PAD - galley.size().y) / 2.0 - 1.0);
        ui.painter().galley(gp, galley, color);

        let is_dir = matches!(it, Item::Dir(_));
        let idx = match it {
            Item::File(i) => Some(i),
            Item::Dir(_) => None,
        };
        let mods = ui.input(|i| i.modifiers);
        if resp.clicked() {
            let k = self.items.iter().position(|&x| x == it);
            if mods.shift && !is_dir && let Some(k) = k {
                // Shift+单击：从起点到这里全部选中
                if self.anchor.is_none() {
                    self.anchor = self.selected.clone();
                }
                self.select_range(l, k);
            } else if mods.command && !is_dir {
                // Ctrl+单击：加入 / 移出多选
                if self.multi.is_empty()
                    && let Some(s) = self.selected.clone().filter(|s| s != &path && l.files.iter().any(|e| &e.path == s))
                {
                    self.multi.insert(s);
                    self.sel_ver += 1;
                }
                self.sel_ver += 1;
                if !self.multi.remove(&path) {
                    self.multi.insert(path.clone());
                }
                self.anchor = Some(path.clone());
            } else {
                self.multi.clear();
                self.sel_ver += 1;
                self.anchor = Some(path.clone());
            }
            self.select(path.clone(), is_dir, out);
        } else if resp.secondary_clicked() && !in_multi {
            self.multi.clear();
            self.sel_ver += 1;
            self.anchor = Some(path.clone());
            self.select(path.clone(), is_dir, out);
        }
        // 拖到其他软件：拖的是多选集合（按住的那张在集合里时），否则只拖这一项
        if resp.drag_started_by(egui::PointerButton::Primary) {
            let paths = if in_multi { self.targets(l) } else { vec![path.clone()] };
            out.push(BAction::DragOut(paths));
        }
        if resp.double_clicked() {
            out.push(match it {
                Item::Dir(_) => BAction::Navigate(path.clone()),
                Item::File(i) => BAction::OpenFile(i),
            });
        }
        let ctx_ = MenuCtx {
            slots,
            is_dir,
            in_viewer: false,
            is_video: !is_dir && crate::video::is_video_path(&path),
            keymap: l.keymap,
            picked: !is_dir && l.marks.is_picked(&path),
        };
        let batch = (in_multi && self.multi.len() > 1).then(|| self.sel_summary(l));
        resp.context_menu(|ui| {
            if let Some(sum) = &batch {
                let ts = &sum.targets;
                if let Some(a) = menu::batch_menu(ui, &ctx_, ts.len(), (2..=4).contains(&sum.imgs), sum.all_picked) {
                    out.push(BAction::Batch(a, ts.clone()));
                    ui.close();
                }
            } else if let Some(a) = menu::file_menu(ui, &ctx_) {
                out.push(BAction::Menu(a, path.clone(), idx));
                ui.close();
            }
        });
    }

    /// 还没有缩略图，或只有临时低清图
    fn needs_thumb(&self, p: &Path) -> bool {
        !matches!(self.textures.get(p), Some(Tex::Ready(_, _, false) | Tex::Failed))
    }

    fn select(&mut self, path: PathBuf, is_dir: bool, out: &mut Vec<BAction>) {
        if self.selected.as_ref() != Some(&path) {
            if !is_dir {
                out.push(BAction::Selected(path.clone()));
            }
            self.selected = Some(path);
        }
    }

    fn keys(&mut self, ctx: &egui::Context, l: &Listing, cfg: &Config, out: &mut Vec<BAction>) {
        let n = self.items.len();
        let cur = self.sel_pos(l);
        let (_, pressed): (egui::Modifiers, Vec<(Key, egui::Modifiers)>) = ctx.input(|i| {
            let keys = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                    // Ctrl+C / Ctrl+X 被 egui-winit 换成了剪贴板事件，这里还原成按键交给快捷键表
                    egui::Event::Copy => Some((Key::C, egui::Modifiers::CTRL)),
                    egui::Event::Cut => Some((Key::X, egui::Modifiers::CTRL)),
                    _ => None,
                })
                .collect();
            (i.modifiers, keys)
        });
        for (key, mods) in pressed {
            let ctrl = mods.command;
            let mut moved: Option<isize> = None;
            // 先查可自定义的快捷键表，没命中再走固定的网格导航
            if let Some(ch) = crate::keymap::Chord::from_egui(key, mods)
                && let Some(a) = l.keymap.lookup(ch, crate::keymap::B)
            {
                use crate::keymap::Act as A;
                match a {
                    A::Back => out.push(BAction::Back),
                    A::Up => match l.dir.and_then(Path::parent) {
                        Some(p) => out.push(BAction::Navigate(p.to_path_buf())),
                        None if l.dir.is_some() => out.push(BAction::Home),
                        None => {}
                    },
                    A::Search => self.focus_search = true,
                    A::Undo => out.push(BAction::Undo),
                    A::Delete => self.multi_action(l, cur, MenuAction::Delete, out),
                    A::DeleteX if cfg.delete_with_x => self.multi_action(l, cur, MenuAction::Delete, out),
                    A::Rename => self.file_action(l, cur, MenuAction::Rename, out),
                    A::Copy if self.multi.len() > 1 => out.push(BAction::Batch(MenuAction::CopyFiles, self.targets(l))),
                    A::Copy => self.file_action(l, cur, MenuAction::CopyImage, out),
                    A::Settings => out.push(BAction::Settings),
                    A::Help => out.push(BAction::Help),
                    A::Pick => {
                        let ts = self.targets(l);
                        if !ts.is_empty() {
                            out.push(BAction::Batch(MenuAction::Pick, ts));
                        }
                    }
                    A::Compare => out.push(BAction::Batch(MenuAction::Compare, self.targets(l))),
                    A::SelectAll => {
                        self.multi = self.items.iter().filter_map(|&it| if let Item::File(i) = it { Some(l.files[i].path.clone()) } else { None }).collect();
                        self.sel_ver += 1;
                    }
                    _ => {}
                }
                if !(a == A::DeleteX && !cfg.delete_with_x) {
                    continue;
                }
            }
            match key {
                Key::ArrowRight if !ctrl => moved = Some(1),
                Key::ArrowLeft if !ctrl => moved = Some(-1),
                Key::ArrowDown => moved = Some(self.cols as isize),
                Key::ArrowUp => moved = Some(-(self.cols as isize)),
                Key::PageDown => moved = Some((self.cols * self.page_rows) as isize),
                Key::PageUp => moved = Some(-((self.cols * self.page_rows) as isize)),
                Key::Home if n > 0 => moved = Some(-(n as isize)),
                Key::End if n > 0 => moved = Some(n as isize),
                Key::Escape if !self.multi.is_empty() => {
                    self.multi.clear();
                    self.sel_ver += 1;
                }
                Key::Enter => {
                    if let Some(k) = cur {
                        out.push(match self.items[k] {
                            Item::Dir(i) => BAction::Navigate(l.dirs[i].path.clone()),
                            Item::File(i) => BAction::OpenFile(i),
                        });
                    }
                }
                Key::Num1 | Key::Num2 | Key::Num3 | Key::Num4 | Key::Num5 | Key::Num6 | Key::Num7 | Key::Num8 | Key::Num9 if !mods.alt => {
                    let s = key as usize - Key::Num1 as usize;
                    let a = if ctrl {
                        MenuAction::SetSlot(s)
                    } else if mods.shift {
                        MenuAction::CopyTo(s)
                    } else {
                        MenuAction::MoveTo(s)
                    };
                    if ctrl {
                        out.push(BAction::Menu(a, PathBuf::new(), None));
                    } else {
                        self.multi_action(l, cur, a, out);
                    }
                }
                _ => {}
            }
            if let Some(d) = moved
                && n > 0
            {
                let from = cur.map_or(if d > 0 { -1 } else { n as isize }, |c| c as isize);
                let to = (from + d).clamp(0, n as isize - 1) as usize;
                let it = self.items[to];
                let p = self.item_path(l, it).to_path_buf();
                if mods.shift {
                    // Shift+方向键：扩大选择范围
                    if self.anchor.is_none() {
                        self.anchor = self.selected.clone().or_else(|| Some(p.clone()));
                    }
                    self.select_range(l, to);
                } else {
                    self.multi.clear();
                    self.sel_ver += 1;
                    self.anchor = Some(p.clone());
                }
                self.select(p, matches!(it, Item::Dir(_)), out);
                self.scroll_to_sel = true;
            }
        }
    }

    /// 多选时对整组执行，否则只对焦点文件
    fn multi_action(&self, l: &Listing, cur: Option<usize>, a: MenuAction, out: &mut Vec<BAction>) {
        if self.multi.len() > 1 {
            out.push(BAction::Batch(a, self.targets(l)));
        } else if self.multi.len() == 1 {
            let p = self.multi.iter().next().cloned().unwrap_or_default();
            let i = l.files.iter().position(|e| e.path == p);
            out.push(BAction::Menu(a, p, i));
        } else {
            self.file_action(l, cur, a, out);
        }
    }

    fn file_action(&self, l: &Listing, cur: Option<usize>, a: MenuAction, out: &mut Vec<BAction>) {
        if let Some(k) = cur
            && let Item::File(i) = self.items[k]
        {
            out.push(BAction::Menu(a, l.files[i].path.clone(), Some(i)));
        }
    }

    fn gc_textures(&mut self) {
        if self.textures.len() <= self.tex_budget {
            return;
        }
        let mut v: Vec<(u64, PathBuf)> = self
            .textures
            .iter()
            .map(|(p, t)| (if let Tex::Ready(_, f, _) = t { *f } else { 0 }, p.clone()))
            .filter(|(f, _)| *f + 2 < self.frame)
            .collect();
        v.sort_unstable_by_key(|x| x.0);
        let excess = self.textures.len() - self.tex_budget * 3 / 4;
        for (_, p) in v.into_iter().take(excess) {
            self.textures.remove(&p);
        }
    }

    // ───────────────────────── 状态栏 ─────────────────────────

    fn status_bar(&mut self, root: &mut Ui, l: &Listing) {
        egui::Panel::bottom("b-status")
            .exact_size(28.0)
            .show_separator_line(false)
            .frame(Frame::new().fill(t::side()).inner_margin(Margin { left: 14, right: 14, top: 0, bottom: 0 }))
            .show(root, |ui| {
                ui.painter().hline(ui.max_rect().x_range(), ui.max_rect().top() + 0.5, t::hairline());
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let Some(_) = l.dir else {
                        ui.label(RichText::new("SwiftView").font(font(12.0)).color(t::text3()));
                        return;
                    };
                    // 汇总只在文件列表变化时算一次
                    if self.status_cache.0 != l.generation {
                        let total: u64 = l.files.iter().map(|e| e.size).sum();
                        let mut s = String::new();
                        if !l.dirs.is_empty() {
                            s.push_str(&crate::tf!("{0} 个文件夹  ·  ", l.dirs.len()));
                        }
                        let videos = l.files.iter().filter(|e| crate::video::is_video_path(&e.path)).count();
                        let images = l.files.len() - videos;
                        if images > 0 || videos == 0 {
                            s.push_str(&crate::tf!("{0} 张图片  ·  ", images));
                        }
                        if videos > 0 {
                            s.push_str(&crate::tf!("{0} 个视频  ·  ", videos));
                        }
                        s.push_str(&crate::util::format_size(total));
                        self.status_cache = (l.generation, s);
                    }
                    let mut s = self.status_cache.1.clone();
                    if !self.filter.is_empty() {
                        s.push_str(&crate::tf!("  ·  筛选出 {0} 项", self.items.len()));
                    }
                    ui.label(RichText::new(s).font(font(12.0)).color(t::text3()));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !self.multi.is_empty() {
                            let sz = self.sel_summary(l).size;
                            ui.label(RichText::new(crate::tf!("已选 {0} 项  ·  {1}", self.multi.len(), crate::util::format_size(sz))).font(font(12.0)).color(t::text2()));
                        } else if let Some(sel) = &self.selected
                            && let Some(e) = l.files.iter().find(|e| &e.path == sel)
                        {
                            let when = crate::util::format_filetime(e.modified);
                            ui.label(RichText::new(format!("{}  ·  {}  ·  {}", e.name, crate::util::format_size(e.size), when)).font(font(12.0)).color(t::text2()));
                        }
                    });
                });
            });
    }

    // ───────────────────────── 主页 ─────────────────────────

    fn home(&mut self, ui: &mut Ui, cfg: &Config, out: &mut Vec<BAction>) {
        if self.logo.is_none() {
            let d = crate::decode::decode_bytes(include_bytes!("../../assets/icon.png")).ok();
            if let Some(d) = d {
                let small = crate::decode::resample::box_downscale_to_fit(&d.rgba, 256);
                let ci = egui::ColorImage::from_rgba_unmultiplied([small.width as usize, small.height as usize], &small.pixels);
                let opts = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
                self.logo = Some(ui.ctx().load_texture("logo", ci, opts));
            }
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let w = ui.available_width().min(760.0);
            let left = (ui.available_width() - w) / 2.0;
            ui.add_space((ui.available_height() * 0.12).max(24.0));
            ui.horizontal(|ui| {
                ui.add_space(left);
                ui.vertical(|ui| {
                    ui.set_width(w);
                    ui.horizontal(|ui| {
                        if let Some(l) = &self.logo {
                            ui.add(egui::Image::new(l).fit_to_exact_size(Vec2::splat(56.0)));
                            ui.add_space(14.0);
                        }
                        ui.vertical(|ui| {
                            ui.add_space(4.0);
                            ui.label(RichText::new("SwiftView").font(font(26.0)).strong().color(t::text()));
                            ui.label(RichText::new(crate::i18n::tr("拖入图片或文件夹，或从下面选一个位置开始")).font(font(13.5)).color(t::text2()));
                        });
                    });
                    ui.add_space(22.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let primary = egui::Button::new(RichText::new(crate::i18n::tr("打开文件夹…")).font(font(13.5)).color(t::on_accent()))
                            .fill(t::accent())
                            .corner_radius(t::r_sm())
                            .min_size(vec2(120.0, 34.0));
                        if ui.add(primary).clicked() {
                            out.push(BAction::PickFolder);
                        }
                        let second = egui::Button::new(RichText::new(crate::i18n::tr("打开图片…")).font(font(13.5))).corner_radius(t::r_sm()).min_size(vec2(104.0, 34.0));
                        if ui.add(second).clicked() {
                            out.push(BAction::PickFile);
                        }
                    });
                    let tw = 172.0;
                    let per = (((w + 10.0) / (tw + 10.0)).floor() as usize).max(1);
                    if cfg.history {
                        let roww = per as f32 * (tw + 10.0) - 10.0;
                        ui.add_space(30.0);
                        ui.allocate_ui_with_layout(vec2(roww, 18.0), Layout::left_to_right(Align::Center), |ui| {
                            ui.label(RichText::new(crate::i18n::tr("最近")).font(font(12.5)).color(t::text3()));
                            if !self.recent.is_empty() {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let b = egui::Button::new(RichText::new(crate::i18n::tr("清空")).font(font(12.0)).color(t::text3())).frame(false);
                                    if ui.add(b).on_hover_text(crate::i18n::tr("清空最近记录和视频播放位置")).clicked() {
                                        out.push(BAction::ClearHistory);
                                    }
                                });
                            }
                        });
                        ui.add_space(8.0);
                        for dirs in [true, false] {
                            let row: Vec<_> = self.recent.iter().filter(|r| r.dir == dirs).take(per).collect();
                            if row.is_empty() {
                                continue;
                            }
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                for r in row {
                                    let ic = if r.dir {
                                        Icon::Folder
                                    } else if crate::video::is_video_path(&r.path) {
                                        Icon::Film
                                    } else {
                                        Icon::Picture
                                    };
                                    if tile(ui, ic, &display_name(&r.path), vec2(tw, 64.0)).on_hover_text(r.path.display().to_string()).clicked() {
                                        out.push(BAction::OpenPath(r.path.clone()));
                                    }
                                }
                            });
                            ui.add_space(10.0);
                        }
                        ui.horizontal(|ui| {
                            paint_icon(ui, Icon::Clock, 13.0, t::text3());
                            ui.add_space(2.0);
                            let msg = if self.recent.is_empty() { crate::i18n::tr("打开过的文件夹和文件会显示在这里 · 历史记录可在 设置 → 常规 关闭") } else { crate::i18n::tr("历史记录已开启 · 可在 设置 → 常规 关闭") };
                            ui.label(RichText::new(msg).font(font(12.0)).color(t::text3()));
                        });
                    }
                    ui.add_space(30.0);
                    ui.label(RichText::new(crate::i18n::tr("位置")).font(font(12.5)).color(t::text3()));
                    ui.add_space(8.0);
                    let mut tiles: Vec<(Icon, String, PathBuf)> = self.places.iter().map(|p| (p.icon, p.label.clone(), p.path.clone())).collect();
                    tiles.extend(cfg.favorites.iter().map(|f| (Icon::Star, display_name(Path::new(f)), PathBuf::from(f))));
                    tiles.extend(self.drives.iter().map(|d| (Icon::Drive, drive_label(d), d.clone())));
                    for chunk in tiles.chunks(per) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            for (ic, label, path) in chunk {
                                if tile(ui, *ic, label, vec2(tw, 64.0)).on_hover_text(path.display().to_string()).clicked() {
                                    out.push(BAction::Navigate(path.clone()));
                                }
                            }
                        });
                        ui.add_space(10.0);
                    }
                    ui.add_space(26.0);
                    ui.horizontal_wrapped(|ui| {
                        for (k, v) in [("Enter", crate::i18n::tr("打开")), ("Backspace", crate::i18n::tr("上一级")), ("Esc", crate::i18n::tr("看图时返回浏览")), ("1-9", crate::i18n::tr("归类")), ("Del", crate::i18n::tr("回收站")), ("I", crate::i18n::tr("图片信息"))] {
                            keycap(ui, k);
                            ui.label(RichText::new(v).font(font(12.0)).color(t::text3()));
                            ui.add_space(12.0);
                        }
                    });
                });
            });
        });
    }
}

fn req(e: &FileEntry, warm: bool) -> ThumbReq {
    ThumbReq { path: e.path.clone(), modified: e.modified, size: e.size, warm }
}

fn single_line(text: &str, size: f32, color: Color32, max_w: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(10.0));
    job
}

fn chevron(ui: &mut Ui) {
    paint_icon(ui, Icon::Chevron, 12.0, t::text3());
}

fn paint_icon(ui: &mut Ui, icon: Icon, size: f32, color: Color32) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    icons::paint(ui.painter(), r, icon, color);
}

fn paint_icon_at(ui: &Ui, r: Rect, icon: Icon, color: Color32) {
    icons::paint(ui.painter(), r, icon, color);
}

/// 侧栏小节标题；`add` 非空时右侧显示 + 按钮，点击返回 true
fn section(ui: &mut Ui, title: &str, add: Option<&str>) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(RichText::new(title).font(font(11.5)).color(t::text3()));
        if let Some(tip) = add {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                clicked = icons::button(ui, Icon::Plus, vec2(22.0, 22.0), tip, false).clicked();
            });
        }
    });
    ui.add_space(2.0);
    clicked
}

fn row(ui: &mut Ui, icon: Icon, label: &str, active: bool, indent: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    if active || resp.hovered() {
        ui.painter().rect_filled(rect, t::r_sm(), if active { t::with_alpha(t::accent(), 0.16) } else { t::fill_hover() });
    }
    let ic = Rect::from_center_size(pos2(rect.left() + indent + 20.0, rect.center().y), Vec2::splat(15.0));
    icons::paint(ui.painter(), ic, icon, if active { t::accent() } else { t::text2() });
    let color = if active { t::text() } else { t::text2() };
    let galley = ui.painter().layout_job(single_line(label, 13.0, color, rect.right() - ic.right() - 16.0));
    ui.painter().galley(pos2(ic.right() + 10.0, rect.center().y - galley.size().y / 2.0), galley, color);
    resp
}

fn tile(ui: &mut Ui, icon: Icon, label: &str, size: Vec2) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter();
    p.rect_filled(rect, t::r_md(), if resp.hovered() { t::fill_hover() } else { t::fill_soft() });
    p.rect_stroke(rect, t::r_md(), t::hairline(), egui::StrokeKind::Inside);
    let ic = Rect::from_center_size(pos2(rect.left() + 28.0, rect.center().y), Vec2::splat(20.0));
    icons::paint(p, ic, icon, if resp.hovered() { t::accent() } else { t::text2() });
    let galley = p.layout_job(single_line(label, 13.0, t::text(), rect.right() - ic.right() - 20.0));
    p.galley(pos2(ic.right() + 12.0, rect.center().y - galley.size().y / 2.0), galley, t::text());
    resp
}

fn keycap(ui: &mut Ui, k: &str) {
    let galley = ui.painter().layout_no_wrap(k.to_string(), font(11.5), t::text2());
    let size = vec2(galley.size().x + 12.0, 20.0);
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(5), t::fill_soft());
    ui.painter().rect_stroke(r, CornerRadius::same(5), t::hairline(), egui::StrokeKind::Inside);
    ui.painter().galley(r.center() - galley.size() / 2.0, galley, t::text2());
}

pub fn display_name(p: &Path) -> String {
    match p.file_name() {
        Some(n) => n.to_string_lossy().to_string(),
        None => {
            let s = p.display().to_string();
            let t = s.trim_end_matches(['\\', '/']);
            if t.is_empty() { s } else { t.to_string() }
        }
    }
}

fn drive_label(d: &Path) -> String {
    let s = d.display().to_string();
    let s = s.trim_end_matches(['\\', '/']);
    if s.is_empty() { "/".into() } else { crate::tf!("本地磁盘 ({0})", s) }
}

#[cfg(windows)]
fn drives() -> Vec<PathBuf> {
    let mask = unsafe { windows::Win32::Storage::FileSystem::GetLogicalDrives() };
    (0..26u8).filter(|i| mask & (1 << i) != 0).map(|i| PathBuf::from(format!("{}:\\", (b'A' + i) as char))).collect()
}

#[cfg(not(windows))]
fn drives() -> Vec<PathBuf> {
    vec![PathBuf::from("/")]
}

#[cfg(windows)]
fn known_places() -> Vec<Place> {
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Downloads, FOLDERID_Pictures, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    let get = |id: &windows::core::GUID| -> Option<PathBuf> {
        unsafe {
            let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
            let s = p.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
            s.map(PathBuf::from)
        }
    };
    [(FOLDERID_Desktop, crate::i18n::tr("桌面"), Icon::Desktop), (FOLDERID_Pictures, crate::i18n::tr("图片"), Icon::Picture), (FOLDERID_Downloads, crate::i18n::tr("下载"), Icon::Download)]
        .iter()
        .filter_map(|(id, label, icon)| get(id).map(|path| Place { label: label.to_string(), path, icon: *icon }))
        .collect()
}

#[cfg(not(windows))]
fn known_places() -> Vec<Place> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
    [(crate::i18n::tr("桌面"), "Desktop", Icon::Desktop), (crate::i18n::tr("图片"), "Pictures", Icon::Picture), (crate::i18n::tr("下载"), "Downloads", Icon::Download)]
        .iter()
        .map(|(l, d, i)| Place { label: l.to_string(), path: home.join(d), icon: *i })
        .filter(|p| p.path.is_dir())
        .collect()
}


/// 视频格子中央的播放标记：半透明深色圆 + 白色三角
fn play_badge(p: &egui::Painter, c: egui::Pos2, rad: f32) {
    p.circle(c, rad, egui::Color32::from_rgba_unmultiplied(10, 10, 12, 150), egui::Stroke::new(1.0, egui::Color32::from_white_alpha(60)));
    let k = rad * 0.42;
    let c = c + vec2(k * 0.18, 0.0);
    p.add(egui::Shape::convex_polygon(
        vec![c + vec2(-k * 0.8, -k), c + vec2(k * 1.1, 0.0), c + vec2(-k * 0.8, k)],
        egui::Color32::from_white_alpha(235),
        egui::Stroke::NONE,
    ));
}
