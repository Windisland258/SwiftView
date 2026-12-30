//! 设置面板（模态）：常规 / 视频 / 快捷键 / 缓存 / 关于。改动即时生效，关闭时写入配置文件。

use crate::config::Config;
use crate::theme::{self as t, font};
use egui::{Button, Color32, RichText, Ui, vec2};

pub struct Stats {
    pub thumb_cache_bytes: u64,
    pub thumb_cache_ok: bool,
    pub thumb_cache_dir: std::path::PathBuf,
    pub folder_sorts: usize,
    pub mem_cache_bytes: u64,
    pub video_marks: usize,
    pub picks: usize,
    pub history: usize,
    pub assoc_registered: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    General,
    Appearance,
    Video,
    Keys,
    Cache,
    About,
}

/// 设置面板自己的界面状态（当前页、正在录哪个键）
#[derive(Default)]
pub struct UiState {
    pub tab: Tab,
    /// 正在录键：(动作, 替换第几个键；None = 新增)
    recording: Option<(crate::keymap::Act, Option<usize>)>,
}

#[derive(Default)]
pub struct SettingsOut {
    pub close: bool,
    pub changed: bool,
    pub pick_slot: Option<usize>,
    pub clear_thumbs: bool,
    pub clear_sorts: bool,
    /// Some(Some(dir)) = 移到 dir；Some(None) = 恢复默认位置
    pub move_cache: Option<Option<std::path::PathBuf>>,
    pub pick_cache_dir: bool,
    pub color_changed: bool,
    pub budget_changed: bool,
    pub keys_changed: bool,
    pub clear_marks: bool,
    pub clear_picks: bool,
    pub clear_history: bool,
    /// 历史记录开关被切换
    pub history_toggled: bool,
    /// Some(true) = 登记到系统，Some(false) = 取消登记
    pub assoc: Option<bool>,
    pub open_default_apps: bool,
    pub pick_shot_dir: bool,
    pub pick_ffmpeg: bool,
    pub theme_changed: bool,
    pub pick_backdrop: bool,
    pub upscale_changed: bool,
    /// 界面语言改了
    pub lang_changed: bool,
}

pub fn show(ctx: &egui::Context, cfg: &mut Config, st: &Stats, ui_st: &mut UiState) -> SettingsOut {
    let mut out = SettingsOut::default();
    if ui_st.tab != Tab::Keys {
        ui_st.recording = None;
    }
    // 录键时先把按键吃掉，免得 Esc 关掉对话框、空格 / 回车触发按钮
    let mut recorded: Option<Option<crate::keymap::Chord>> = None;
    if ui_st.recording.is_some() {
        ctx.input_mut(|i| {
            let mut keep = Vec::new();
            for e in std::mem::take(&mut i.events) {
                let k = match &e {
                    egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                    egui::Event::Copy => Some((egui::Key::C, egui::Modifiers::CTRL)),
                    egui::Event::Cut => Some((egui::Key::X, egui::Modifiers::CTRL)),
                    egui::Event::Paste(_) => Some((egui::Key::V, egui::Modifiers::CTRL)),
                    egui::Event::Key { .. } | egui::Event::Text(_) => None,
                    _ => {
                        keep.push(e);
                        None
                    }
                };
                if let Some((key, m)) = k
                    && recorded.is_none()
                {
                    if key == egui::Key::Escape && !m.any() {
                        recorded = Some(None);
                    } else if let Some(c) = crate::keymap::Chord::from_egui(key, m) {
                        recorded = Some(Some(c));
                    }
                }
            }
            i.events = keep;
            i.keys_down.clear();
        });
    }
    if let (Some(r), Some((act, slot))) = (recorded, ui_st.recording) {
        ui_st.recording = None;
        if let Some(c) = r {
            let km = crate::keymap::Keymap::build(&cfg.keys);
            let mut v = km.binds.get(&act).cloned().unwrap_or_default();
            match slot {
                Some(i) if i < v.len() => v[i] = c,
                _ => v.push(c),
            }
            let mut seen = Vec::new();
            v.retain(|x| if seen.contains(x) { false } else { seen.push(*x); true });
            crate::keymap::set_binding(&mut cfg.keys, act, &v);
            out.keys_changed = true;
            out.changed = true;
        }
    }
    let recording = ui_st.recording.is_some();
    let modal = egui::Modal::new(egui::Id::unique("settings-modal"))
        .frame(egui::Frame::new().fill(t::dialog()).stroke(t::hairline()).corner_radius(t::r_md()).inner_margin(egui::Margin::same(22)))
        .show(ctx, |ui| {
            ui.set_width(600.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(crate::i18n::tr("设置")).font(font(17.0)).strong());
                ui.add_space(14.0);
                tabs(ui, &mut ui_st.tab);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::browser::icons::button(ui, crate::browser::icons::Icon::Close, vec2(28.0, 28.0), "", false).clicked() {
                        out.close = true;
                    }
                });
            });
            ui.add_space(6.0);
            ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), t::hairline());
            ui.add_space(4.0);
            // 固定高度：切换页签时对话框不跳动
            let h = (ctx.content_rect().height() - 190.0).clamp(240.0, 560.0);
            egui::ScrollArea::vertical().id_salt(ui_st.tab as u8).max_height(h).min_scrolled_height(h).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                match ui_st.tab {
                    Tab::General => {
                        general(ui, cfg, st, &mut out);
                        slots(ui, cfg, &mut out);
                    }
                    Tab::Appearance => appearance(ui, cfg, &mut out),
                    Tab::Video => video(ui, cfg, st, &mut out),
                    Tab::Keys => keys(ui, cfg, ui_st, &mut out),
                    Tab::Cache => cache(ui, cfg, st, &mut out),
                    Tab::About => about(ui),
                }
            });
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let done = Button::new(RichText::new(crate::i18n::tr("完成")).font(font(13.5)).color(t::on_accent())).fill(t::accent()).min_size(vec2(84.0, 32.0));
                if ui.add(done).clicked() {
                    out.close = true;
                }
            });
        });
    if !recording && modal.should_close() {
        out.close = true;
    }
    if out.close {
        ui_st.recording = None;
    }
    out
}

fn tabs(ui: &mut Ui, tab: &mut Tab) {
    ui.spacing_mut().item_spacing.x = 2.0;
    for (v, l) in [(Tab::General, crate::i18n::tr("常规")), (Tab::Appearance, crate::i18n::tr("外观")), (Tab::Video, crate::i18n::tr("视频")), (Tab::Keys, crate::i18n::tr("快捷键")), (Tab::Cache, crate::i18n::tr("缓存")), (Tab::About, crate::i18n::tr("关于"))] {
        let on = *tab == v;
        let b = Button::new(RichText::new(l).font(font(13.0)).color(if on { t::text() } else { t::text3() }))
            .fill(if on { t::fill_soft() } else { Color32::TRANSPARENT })
            .stroke(egui::Stroke::NONE)
            .corner_radius(t::r_sm())
            .min_size(vec2(0.0, 28.0));
        if ui.add(b).clicked() {
            *tab = v;
        }
    }
}

fn heading(ui: &mut Ui, s: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(s).font(font(12.5)).color(t::text3()));
    ui.add_space(2.0);
}

fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        let lw = if crate::i18n::lang() == crate::i18n::Lang::Zh { 150.0 } else { 190.0 };
        ui.allocate_ui_with_layout(vec2(lw, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(lw);
            ui.label(RichText::new(label).font(font(13.5)).color(t::text()));
        });
        add(ui);
    });
}

fn seg<T: PartialEq + Copy>(ui: &mut Ui, v: &mut T, opts: &[(T, &str)]) -> bool {
    let mut changed = false;
    ui.spacing_mut().item_spacing.x = 4.0;
    for (o, l) in opts {
        let on = *v == *o;
        let b = Button::new(RichText::new(*l).font(font(13.0)).color(if on { t::on_accent() } else { t::text2() }))
            .fill(if on { t::accent() } else { t::fill_soft() })
            .corner_radius(t::r_sm())
            .min_size(vec2(0.0, 26.0));
        if ui.add(b).clicked() && !on {
            *v = *o;
            changed = true;
        }
    }
    changed
}

fn check(ui: &mut Ui, v: &mut bool, text: &str) -> bool {
    ui.scope(|ui| {
        let vis = ui.visuals_mut();
        vis.widgets.inactive.bg_fill = t::fill_hover();
        vis.widgets.hovered.bg_fill = t::with_alpha(t::accent(), 0.25);
        vis.widgets.inactive.fg_stroke = egui::Stroke::new(1.6, t::accent());
        vis.widgets.hovered.fg_stroke = egui::Stroke::new(1.6, t::accent());
        vis.widgets.active.fg_stroke = egui::Stroke::new(1.6, t::accent());
        ui.checkbox(v, RichText::new(text).font(font(13.0)).color(t::text2())).changed()
    })
    .inner
}

fn general(ui: &mut Ui, cfg: &mut Config, st: &Stats, out: &mut SettingsOut) {
    use crate::i18n::Lang;
    heading(ui, "语言 · 言語 · Language");
    row(ui, crate::i18n::tr("界面语言"), |ui| {
        let mut cur = crate::i18n::lang();
        let opts: Vec<(Lang, &str)> = Lang::ALL.iter().map(|l| (*l, l.native())).collect();
        if seg(ui, &mut cur, &opts) {
            cfg.lang = cur.code().to_string();
            out.changed = true;
            out.lang_changed = true;
        }
    });
    heading(ui, crate::i18n::tr("操作"));
    row(ui, crate::i18n::tr("滚轮"), |ui| out.changed |= seg(ui, &mut cfg.wheel_zoom, &[(true, crate::i18n::tr("缩放")), (false, crate::i18n::tr("切换图片"))]));
    row(ui, crate::i18n::tr("看图时按 Esc"), |ui| out.changed |= seg(ui, &mut cfg.esc_to_browser, &[(true, crate::i18n::tr("返回浏览")), (false, crate::i18n::tr("退出程序"))]));
    row(ui, crate::i18n::tr("长按放大倍率"), |ui| {
        let mut v = (cfg.hold_scale * 2.0).round() as u32;
        if seg(ui, &mut v, &[(2, "100%"), (3, "150%"), (4, "200%")]) {
            cfg.hold_scale = v as f32 / 2.0;
            out.changed = true;
        }
    });
    row(ui, crate::i18n::tr("删除"), |ui| out.changed |= check(ui, &mut cfg.delete_with_x, crate::i18n::tr("X 键也可删除到回收站")));
    heading(ui, crate::i18n::tr("隐私"));
    row(ui, crate::i18n::tr("历史记录"), |ui| {
        if check(ui, &mut cfg.history, crate::i18n::tr("记住最近打开的文件夹、文件和视频播放位置")) {
            out.changed = true;
            out.history_toggled = true;
        }
    });
    row(ui, "", |ui| {
        let tip = if cfg.history { crate::tf!("已记录 {0} 条 · 关闭后会立即清空，不再记录", st.history) } else { crate::i18n::tr("已关闭：不记录任何浏览历史").to_string() };
        ui.label(RichText::new(tip).font(font(12.0)).color(t::text3()));
        if cfg.history && st.history > 0 && ui.add(Button::new(RichText::new(crate::i18n::tr("清空")).font(font(12.5))).min_size(vec2(52.0, 24.0))).clicked() {
            out.clear_history = true;
        }
    });
    heading(ui, crate::i18n::tr("显示"));
    row(ui, crate::i18n::tr("窗口大小"), |ui| out.changed |= check(ui, &mut cfg.fit_window, crate::i18n::tr("双击打开图片时，按图片大小和比例开窗口")));
    row(ui, crate::i18n::tr("切图动画"), |ui| out.changed |= check(ui, &mut cfg.crossfade, crate::i18n::tr("淡入淡出")));
    row(ui, crate::i18n::tr("小图放大"), |ui| {
        let mut v = cfg.upscale_max.round() as u32;
        if seg(ui, &mut v, &[(1, crate::i18n::tr("不放大")), (2, crate::i18n::tr("最多 2×")), (3, crate::i18n::tr("最多 3×")), (4, crate::i18n::tr("最多 4×")), (0, crate::i18n::tr("铺满窗口"))]) {
            cfg.upscale_max = v as f32;
            out.changed = true;
            out.upscale_changed = true;
        }
    });
    row(ui, "", |ui| {
        ui.label(RichText::new(crate::i18n::tr("低分辨率图片和视频自动放大到适应窗口，用双三次插值保持清晰")).font(font(12.0)).color(t::text3()));
    });
    row(ui, crate::i18n::tr("看图按钮"), |ui| out.changed |= check(ui, &mut cfg.nav_buttons, crate::i18n::tr("右上角关闭按钮和左右翻页箭头（鼠标不动时自动隐藏）")));
    row(ui, crate::i18n::tr("色彩管理"), |ui| {
        if check(ui, &mut cfg.color_management, crate::i18n::tr("按图片 ICC 与显示器配置转换颜色")) {
            out.changed = true;
            out.color_changed = true;
        }
    });
    if cfg!(windows) {
        heading(ui, crate::i18n::tr("系统"));
        row(ui, crate::i18n::tr("默认看图软件"), |ui| {
            if st.assoc_registered {
                ui.label(RichText::new(crate::i18n::tr("已登记")).font(font(13.0)).color(t::text2()));
                if ui.add(Button::new(RichText::new(crate::i18n::tr("去系统里设为默认…")).font(font(12.5))).min_size(vec2(0.0, 24.0))).clicked() {
                    out.open_default_apps = true;
                }
                if ui.add(Button::new(RichText::new(crate::i18n::tr("取消登记")).font(font(12.5))).min_size(vec2(0.0, 24.0))).clicked() {
                    out.assoc = Some(false);
                }
            } else if ui
                .add(Button::new(RichText::new(crate::i18n::tr("登记到“打开方式”和默认应用")).font(font(12.5))).min_size(vec2(0.0, 24.0)))
                .on_hover_text(crate::i18n::tr("只写当前用户的注册表，不需要管理员权限，随时可以取消"))
                .clicked()
            {
                out.assoc = Some(true);
            }
        });
    }
}

fn appearance(ui: &mut Ui, cfg: &mut Config, out: &mut SettingsOut) {
    use crate::theme::{self as th, ThemeId};
    heading(ui, crate::i18n::tr("主题"));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        for id in ThemeId::ALL {
            if theme_card(ui, cfg, id) && cfg.theme_id() != id {
                cfg.theme = id.key().into();
                out.theme_changed = true;
                out.changed = true;
            }
        }
    });
    let id = cfg.theme_id();
    ui.add_space(2.0);
    ui.label(RichText::new(format!("{} · {}", id.name(), id.blurb())).font(font(12.0)).color(t::text3()));

    if id == ThemeId::Custom {
        heading(ui, crate::i18n::tr("背景图片（显示在浏览页）"));
        row(ui, crate::i18n::tr("图片"), |ui| {
            let set = !cfg.backdrop.trim().is_empty();
            let w = (ui.available_width() - if set { 120.0 } else { 70.0 }).max(80.0);
            ui.allocate_ui_with_layout(vec2(w, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_width(w);
                let (text, c) = if set { (cfg.backdrop.clone(), t::text2()) } else { (crate::i18n::tr("未选择").into(), t::text3()) };
                ui.add(egui::Label::new(RichText::new(text).font(font(12.5)).color(c)).truncate());
            });
            if ui.add(Button::new(RichText::new(crate::i18n::tr("选择…")).font(font(12.5))).min_size(vec2(56.0, 24.0))).clicked() {
                out.pick_backdrop = true;
            }
            if set && ui.add(Button::new(RichText::new(crate::i18n::tr("清除")).font(font(12.5))).min_size(vec2(48.0, 24.0))).clicked() {
                cfg.backdrop.clear();
                out.theme_changed = true;
                out.changed = true;
            }
        });
        row(ui, crate::i18n::tr("遮罩浓度"), |ui| {
            let r = ui.scope(|ui| {
                t::slider_style(ui);
                ui.add(egui::Slider::new(&mut cfg.backdrop_dim, 0.0..=0.9).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)).trailing_fill(true))
            }).inner;
            if r.changed() {
                out.changed = true;
            }
        });
        row(ui, crate::i18n::tr("基础明暗"), |ui| {
            if seg(ui, &mut cfg.custom_dark, &[(true, crate::i18n::tr("深色")), (false, crate::i18n::tr("浅色"))]) {
                // 换底色时清掉自定义的底色和文字色，避免深色文字配深色背景
                if let Some(o) = cfg.theme_colors.get_mut(id.key()) {
                    o.bg = None;
                    o.side = None;
                    o.canvas = None;
                    o.text = None;
                }
                out.theme_changed = true;
                out.changed = true;
            }
        });
    }

    heading(ui, &crate::tf!("颜色（只影响「{0}」）", id.name()));
    let seed = th::seed_for(&th::ThemeCfg { id, overrides: &cfg.theme_colors, custom_dark: cfg.custom_dark });
    let base = th::preset(id, cfg.custom_dark);
    type Pick = fn(&mut th::Overrides) -> &mut Option<String>;
    let rows: [(&str, egui::Color32, egui::Color32, Pick); 5] = [
        (crate::i18n::tr("强调色"), seed.accent, base.accent, |o| &mut o.accent),
        (crate::i18n::tr("浏览背景"), seed.bg, base.bg, |o| &mut o.bg),
        (crate::i18n::tr("侧栏与面板"), seed.side, base.side, |o| &mut o.side),
        (crate::i18n::tr("看图背景"), seed.canvas, base.canvas, |o| &mut o.canvas),
        (crate::i18n::tr("文字"), seed.text, base.text, |o| &mut o.text),
    ];
    for (label, cur, def, pick) in rows {
        row(ui, label, |ui| {
            let mut c = cur;
            let r = ui
                .scope(|ui| {
                    // 浅色色块在对话框上看不清边界：加一圈细线
                    ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, t::with_alpha(t::text3(), 0.6));
                    ui.visuals_mut().widgets.hovered.bg_stroke = egui::Stroke::new(1.0, t::text2());
                    egui::color_picker::color_edit_button_srgba(ui, &mut c, egui::color_picker::Alpha::Opaque)
                })
                .inner;
            let mut new = None;
            if r.changed() {
                new = Some(Some(th::hex(c)));
            }
            if label == crate::i18n::tr("强调色") {
                ui.add_space(6.0);
                for sw in ACCENTS {
                    let (rect, r) = ui.allocate_exact_size(vec2(18.0, 18.0), egui::Sense::click());
                    let on = sw == cur;
                    ui.painter().circle_filled(rect.center(), if r.hovered() || on { 8.0 } else { 7.0 }, sw);
                    if on {
                        ui.painter().circle_stroke(rect.center(), 10.0, egui::Stroke::new(1.5, t::text2()));
                    }
                    if r.clicked() {
                        new = Some(Some(th::hex(sw)));
                    }
                }
            }
            ui.label(RichText::new(th::hex(cur)).font(egui::FontId::monospace(11.5)).color(t::text3()));
            if cur != def && ui.add(Button::new(RichText::new(crate::i18n::tr("恢复")).font(font(12.0)).color(t::text3())).fill(Color32::TRANSPARENT).min_size(vec2(0.0, 22.0))).clicked() {
                new = Some(None);
            }
            if let Some(v) = new {
                let o = cfg.theme_colors.entry(id.key().into()).or_default();
                *pick(o) = v;
                if *o == th::Overrides::default() {
                    cfg.theme_colors.remove(id.key());
                }
                out.theme_changed = true;
                out.changed = true;
            }
        });
    }
    if cfg.theme_colors.contains_key(id.key()) {
        ui.add_space(4.0);
        if ui.add(Button::new(RichText::new(crate::i18n::tr("这套主题全部恢复默认颜色")).font(font(12.5))).min_size(vec2(0.0, 26.0))).clicked() {
            cfg.theme_colors.remove(id.key());
            out.theme_changed = true;
            out.changed = true;
        }
    }
}

/// 强调色快捷色板
const ACCENTS: [Color32; 8] = [
    Color32::from_rgb(0x35, 0x66, 0xF0),
    Color32::from_rgb(0x8C, 0xA6, 0xFF),
    Color32::from_rgb(0x2B, 0xB5, 0xA8),
    Color32::from_rgb(0x5B, 0xB8, 0x5D),
    Color32::from_rgb(0xFF, 0x9F, 0x1C),
    Color32::from_rgb(0xF0, 0x5A, 0x4F),
    Color32::from_rgb(0xE0, 0x6C, 0x9F),
    Color32::from_rgb(0x9B, 0x7B, 0xF0),
];

/// 主题卡片：缩略示意（侧栏、网格、强调色按钮）+ 名称
fn theme_card(ui: &mut Ui, cfg: &Config, id: crate::theme::ThemeId) -> bool {
    use crate::theme as th;
    let seed = th::seed_for(&th::ThemeCfg { id, overrides: &cfg.theme_colors, custom_dark: cfg.custom_dark });
    let p = th::Palette::from_seed(&seed, false);
    let selected = cfg.theme_id() == id;
    let (rect, r) = ui.allocate_exact_size(vec2(128.0, 112.0), egui::Sense::click());
    let pr = egui::Rect::from_min_size(rect.min, vec2(128.0, 82.0));
    let painter = ui.painter();
    let cr = egui::CornerRadius::same(p.r_md.min(10));
    painter.rect_filled(pr, cr, p.bg);
    if id == th::ThemeId::Custom && !cfg.backdrop.trim().is_empty() {
        // 有背景图：用强调色到底色的斜向渐变示意
        let mut mesh = egui::Mesh::default();
        let (a, b) = (t::with_alpha(p.accent, 0.55), p.bg);
        mesh.colored_vertex(pr.left_top(), a);
        mesh.colored_vertex(pr.right_top(), b);
        mesh.colored_vertex(pr.right_bottom(), b);
        mesh.colored_vertex(pr.left_bottom(), a);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(mesh);
    }
    let side = egui::Rect::from_min_size(pr.min, vec2(30.0, pr.height()));
    painter.rect_filled(side, egui::CornerRadius { nw: cr.nw, sw: cr.sw, ne: 0, se: 0 }, p.side);
    for i in 0..4 {
        painter.rect_filled(egui::Rect::from_min_size(side.min + vec2(6.0, 10.0 + i as f32 * 9.0), vec2(if i == 1 { 18.0 } else { 14.0 }, 3.0)), 1.5, if i == 1 { p.accent } else { p.text3 });
    }
    let tile_r = egui::CornerRadius::same(p.r_sm.min(4));
    for row in 0..2 {
        for col in 0..3 {
            let tr = egui::Rect::from_min_size(pr.min + vec2(38.0 + col as f32 * 29.0, 10.0 + row as f32 * 30.0), vec2(24.0, 24.0));
            painter.rect_filled(tr, tile_r, if row == 0 && col == 0 { th::with_alpha(p.accent, 0.35) } else { p.fill_hover });
        }
    }
    painter.rect_filled(egui::Rect::from_min_size(pr.min + vec2(96.0, 68.0), vec2(24.0, 7.0)), 3.5, p.accent);
    painter.rect_stroke(pr, cr, egui::Stroke::new(if selected { 2.0 } else { 1.0 }, if selected { t::accent() } else if r.hovered() { t::text3() } else { t::hairline_color() }), egui::StrokeKind::Outside);
    let g = painter.layout_no_wrap(id.name().into(), font(12.5), if selected { t::text() } else { t::text2() });
    painter.galley(egui::pos2(rect.center().x - g.size().x / 2.0, pr.bottom() + 9.0), g, t::text());
    r.on_hover_text(id.blurb()).clicked()
}

fn video(ui: &mut Ui, cfg: &mut Config, st: &Stats, out: &mut SettingsOut) {
    heading(ui, crate::i18n::tr("播放"));
    row(ui, crate::i18n::tr("播完后"), |ui| {
        let mut v = if cfg.video_loop { 1 } else if cfg.video_autonext { 2 } else { 0 };
        if seg(ui, &mut v, &[(0, crate::i18n::tr("停止")), (1, crate::i18n::tr("循环")), (2, crate::i18n::tr("播放下一个"))]) {
            cfg.video_loop = v == 1;
            cfg.video_autonext = v == 2;
            out.changed = true;
        }
    });
    heading(ui, crate::i18n::tr("截图"));
    row(ui, crate::i18n::tr("保存到"), |ui| {
        out.changed |= seg(ui, &mut cfg.shot_place, &[(0, crate::i18n::tr("视频旁 _screenshots")), (1, crate::i18n::tr("视频同目录")), (2, crate::i18n::tr("自定义"))]);
    });
    if cfg.shot_place == 2 {
        row(ui, "", |ui| {
            let set = !cfg.shot_dir.trim().is_empty();
            let w = (ui.available_width() - 80.0).max(80.0);
            ui.allocate_ui_with_layout(vec2(w, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_width(w);
                let (text, c) = if set { (cfg.shot_dir.clone(), t::text2()) } else { (crate::i18n::tr("未选择（先存到 _screenshots）").into(), t::text3()) };
                ui.add(egui::Label::new(RichText::new(text).font(font(12.5)).color(c)).truncate());
            });
            if ui.add(Button::new(RichText::new(crate::i18n::tr("选择…")).font(font(12.5))).min_size(vec2(56.0, 24.0))).clicked() {
                out.pick_shot_dir = true;
            }
        });
    }
    row(ui, crate::i18n::tr("格式"), |ui| out.changed |= seg(ui, &mut cfg.shot_jpg, &[(false, crate::i18n::tr("PNG 无损")), (true, crate::i18n::tr("JPG 高质量"))]));
    ui.label(RichText::new(crate::i18n::tr("文件名形如 视频名_00h12m34s560ms_marked.png；每次截图都会在该位置自动打点。")).font(font(12.0)).color(t::text3()));
    heading(ui, crate::i18n::tr("快剪（入出点无损导出）"));
    row(ui, "ffmpeg", |ui| {
        let found = crate::clip::find_ffmpeg(&cfg.ffmpeg_path);
        let w = (ui.available_width() - if cfg.ffmpeg_path.is_empty() { 70.0 } else { 140.0 }).max(80.0);
        ui.allocate_ui_with_layout(vec2(w, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(w);
            let (text, c) = match &found {
                Some(p) => (p.display().to_string(), t::text2()),
                None => (crate::i18n::tr("未找到：把 ffmpeg.exe 放到 SwiftView 旁边，或点“选择…”").into(), t::warn()),
            };
            ui.add(egui::Label::new(RichText::new(text).font(font(12.5)).color(c)).truncate());
        });
        if ui.add(Button::new(RichText::new(crate::i18n::tr("选择…")).font(font(12.5))).min_size(vec2(56.0, 24.0))).clicked() {
            out.pick_ffmpeg = true;
        }
        if !cfg.ffmpeg_path.is_empty() && ui.add(Button::new(RichText::new(crate::i18n::tr("自动")).font(font(12.5))).min_size(vec2(0.0, 24.0))).clicked() {
            cfg.ffmpeg_path.clear();
            out.changed = true;
        }
    });
    ui.label(RichText::new(crate::i18n::tr("看视频时 Shift+I / Shift+O 设入点出点，Ctrl+Shift+E 导出到视频旁的 _clips 文件夹。不重新编码，起点会对齐到前一个关键帧（通常早 1~2 秒）。")).font(font(12.0)).color(t::text3()));
    heading(ui, crate::i18n::tr("时间轴标记"));
    row(ui, crate::i18n::tr("已保存"), |ui| {
        ui.label(RichText::new(crate::tf!("{0} 个视频有标记（只存在本机）", st.video_marks)).font(font(13.0)).color(t::text2()));
        if st.video_marks > 0 && ui.add(Button::new(RichText::new(crate::i18n::tr("清空视频标记记录")).font(font(12.5))).min_size(vec2(0.0, 24.0))).clicked() {
            out.clear_marks = true;
        }
    });
}

fn keys(ui: &mut Ui, cfg: &mut Config, st: &mut UiState, out: &mut SettingsOut) {
    use crate::keymap::{self as k, Keymap};
    let km = Keymap::build(&cfg.keys);
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let tip = if st.recording.is_some() { crate::i18n::tr("按下新的组合键，Esc 取消") } else if km.has_conflicts() { crate::i18n::tr("红色的键有冲突，同一界面里只会触发其中一个") } else { crate::i18n::tr("单击按键可修改，右键删除；+ 添加第二个键") };
        let c = if st.recording.is_some() { t::accent() } else if km.has_conflicts() { t::danger() } else { t::text3() };
        ui.label(RichText::new(tip).font(font(12.5)).color(c));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !cfg.keys.is_empty() && ui.add(Button::new(RichText::new(crate::i18n::tr("全部恢复默认")).font(font(12.5))).min_size(vec2(0.0, 24.0))).clicked() {
                cfg.keys.clear();
                st.recording = None;
                out.keys_changed = true;
                out.changed = true;
            }
        });
    });
    for g in k::GROUPS {
        heading(ui, crate::i18n::tr(g));
        for d in k::DEFS.iter().filter(|d| d.group == *g) {
            ui.horizontal(|ui| {
                ui.set_min_height(28.0);
                ui.allocate_ui_with_layout(vec2(220.0, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(220.0);
                    ui.label(RichText::new(crate::i18n::tr(d.label)).font(font(13.0)).color(t::text()));
                });
                ui.spacing_mut().item_spacing.x = 6.0;
                let chords = km.binds.get(&d.act).cloned().unwrap_or_default();
                let mut remove = None;
                for (i, c) in chords.iter().enumerate() {
                    let rec = st.recording == Some((d.act, Some(i)));
                    let clash = km.conflicts(d.act, *c);
                    let r = chip(ui, if rec { crate::i18n::tr("按键…").into() } else { c.label() }, rec, !clash.is_empty());
                    let r = if clash.is_empty() {
                        r
                    } else {
                        let names: Vec<&str> = clash.iter().map(|a| crate::i18n::tr(k::def(*a).label)).collect();
                        r.on_hover_text(crate::tf!("与「{0}」冲突", names.join(crate::i18n::tr("」「"))))
                    };
                    if r.clicked() {
                        st.recording = if rec { None } else { Some((d.act, Some(i))) };
                    }
                    if r.secondary_clicked() {
                        remove = Some(i);
                    }
                }
                let adding = st.recording == Some((d.act, None));
                if chords.len() < 3 || adding {
                    let r = chip(ui, if adding { crate::i18n::tr("按键…").into() } else { "+".into() }, adding, false);
                    if r.clicked() {
                        st.recording = if adding { None } else { Some((d.act, None)) };
                    }
                }
                if let Some(i) = remove {
                    let mut v = chords.clone();
                    v.remove(i);
                    k::set_binding(&mut cfg.keys, d.act, &v);
                    out.keys_changed = true;
                    out.changed = true;
                }
                if cfg.keys.contains_key(d.id) {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let b = Button::new(RichText::new(crate::i18n::tr("恢复")).font(font(12.0)).color(t::text3())).fill(Color32::TRANSPARENT).min_size(vec2(0.0, 22.0));
                        if ui.add(b).on_hover_text(crate::tf!("默认：{0}", d.defaults.join("  "))).clicked() {
                            cfg.keys.remove(d.id);
                            st.recording = None;
                            out.keys_changed = true;
                            out.changed = true;
                        }
                    });
                }
            });
        }
    }
    heading(ui, crate::i18n::tr("固定按键"));
    ui.label(RichText::new(crate::i18n::tr("Esc 返回 / 退出 · 1~9 移动到归类目录（Shift 复制，Ctrl 设置）· 浏览页方向键 / PgUp / PgDn / Home / End / Enter 导航")).font(font(12.0)).color(t::text3()));
}

fn chip(ui: &mut Ui, text: String, recording: bool, clash: bool) -> egui::Response {
    let (fill, stroke, color) = if recording {
        (t::with_alpha(t::accent(), 0.16), egui::Stroke::new(1.0, t::accent()), t::accent())
    } else if clash {
        (t::with_alpha(t::danger(), 0.14), egui::Stroke::new(1.0, t::danger()), t::danger())
    } else {
        (t::fill_soft(), t::hairline(), t::text2())
    };
    let b = Button::new(RichText::new(text).font(font(12.5)).color(color)).fill(fill).stroke(stroke).corner_radius(egui::CornerRadius::same(5)).min_size(vec2(34.0, 24.0));
    ui.add(b)
}

fn slots(ui: &mut Ui, cfg: &mut Config, out: &mut SettingsOut) {
    heading(ui, crate::i18n::tr("归类目录（看图时按 1~9 移动，Shift+数字复制）"));
    for i in 0..9 {
        ui.horizontal(|ui| {
            ui.set_min_height(28.0);
            let k = egui::Frame::new().fill(t::fill_soft()).stroke(t::hairline()).corner_radius(egui::CornerRadius::same(5)).inner_margin(egui::Margin::symmetric(7, 2));
            k.show(ui, |ui| ui.label(RichText::new(format!("{}", i + 1)).font(font(12.0)).color(t::text2())));
            ui.add_space(6.0);
            let set = !cfg.slots[i].trim().is_empty();
            let w = ui.available_width() - 130.0;
            let text = if set { cfg.slots[i].clone() } else { crate::i18n::tr("未设置").into() };
            let color = if set { t::text() } else { t::text3() };
            ui.allocate_ui_with_layout(vec2(w, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_width(w);
                ui.add(egui::Label::new(RichText::new(text).font(font(13.0)).color(color)).truncate());
            });
            if ui.add(Button::new(RichText::new(crate::i18n::tr("选择…")).font(font(12.5))).min_size(vec2(56.0, 24.0))).clicked() {
                out.pick_slot = Some(i);
            }
            if set && ui.add(Button::new(RichText::new(crate::i18n::tr("清除")).font(font(12.5))).min_size(vec2(48.0, 24.0))).clicked() {
                cfg.slots[i].clear();
                out.changed = true;
            }
        });
    }
}

fn cache(ui: &mut Ui, cfg: &mut Config, st: &Stats, out: &mut SettingsOut) {
    heading(ui, crate::i18n::tr("缓存"));
    row(ui, crate::i18n::tr("预读内存上限"), |ui| {
        let mut gb = cfg.cache_budget_mb as f32 / 1024.0;
        let r = ui.scope(|ui| {
            t::slider_style(ui);
            ui.add(egui::Slider::new(&mut gb, 0.5..=16.0).step_by(0.5).suffix(" GB").trailing_fill(true))
        }).inner;
        if r.changed() {
            cfg.cache_budget_mb = (gb * 1024.0) as u64;
            out.changed = true;
            out.budget_changed = true;
        }
        ui.label(RichText::new(crate::tf!("当前 {0}", crate::util::format_size(st.mem_cache_bytes))).font(font(12.0)).color(t::text3()));
    });
    row(ui, crate::i18n::tr("缩略图缓存上限"), |ui| {
        let mut gb = cfg.thumb_cache_mb as f32 / 1024.0;
        let r = ui.scope(|ui| {
            t::slider_style(ui);
            ui.add(egui::Slider::new(&mut gb, 0.25..=8.0).step_by(0.25).suffix(" GB").trailing_fill(true))
        }).inner;
        if r.changed() {
            cfg.thumb_cache_mb = (gb * 1024.0) as u64;
            out.changed = true;
        }
    });
    row(ui, crate::i18n::tr("缩略图缓存"), |ui| {
        let s = if st.thumb_cache_ok { crate::tf!("磁盘占用 {0}", crate::util::format_size(st.thumb_cache_bytes)) } else { crate::i18n::tr("被另一个窗口占用，本窗口只用内存").into() };
        ui.label(RichText::new(s).font(font(13.0)).color(t::text2()));
        if st.thumb_cache_ok && ui.add(Button::new(RichText::new(crate::i18n::tr("清空")).font(font(12.5))).min_size(vec2(52.0, 24.0))).clicked() {
            out.clear_thumbs = true;
        }
    });
    row(ui, crate::i18n::tr("缩略图缓存位置"), |ui| {
        let custom = !cfg.cache_dir.trim().is_empty();
        let w = (ui.available_width() - if custom { 150.0 } else { 70.0 }).max(80.0);
        ui.allocate_ui_with_layout(vec2(w, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(w);
            ui.add(egui::Label::new(RichText::new(st.thumb_cache_dir.display().to_string()).font(font(12.5)).color(t::text2())).truncate())
                .on_hover_text(st.thumb_cache_dir.display().to_string());
        });
        if ui.add(Button::new(RichText::new(crate::i18n::tr("更改…")).font(font(12.5))).min_size(vec2(56.0, 24.0))).clicked() {
            out.pick_cache_dir = true;
        }
        if custom && ui.add(Button::new(RichText::new(crate::i18n::tr("恢复默认")).font(font(12.5))).min_size(vec2(0.0, 24.0))).clicked() {
            out.move_cache = Some(None);
        }
    });
    row(ui, crate::i18n::tr("视频标记"), |ui| {
        ui.label(RichText::new(crate::tf!("{0} 个视频", st.video_marks)).font(font(13.0)).color(t::text2()));
        if st.video_marks > 0 && ui.add(Button::new(RichText::new(crate::i18n::tr("清空")).font(font(12.5))).min_size(vec2(52.0, 24.0))).clicked() {
            out.clear_marks = true;
        }
    });
    row(ui, crate::i18n::tr("精选"), |ui| {
        ui.label(RichText::new(crate::tf!("{0} 个文件", st.picks)).font(font(13.0)).color(t::text2()));
        if st.picks > 0 && ui.add(Button::new(RichText::new(crate::i18n::tr("清空")).font(font(12.5))).min_size(vec2(52.0, 24.0))).clicked() {
            out.clear_picks = true;
        }
    });
    row(ui, crate::i18n::tr("文件夹排序记忆"), |ui| {
        ui.label(RichText::new(crate::tf!("{0} 个文件夹", st.folder_sorts)).font(font(13.0)).color(t::text2()));
        if st.folder_sorts > 0 && ui.add(Button::new(RichText::new(crate::i18n::tr("清空")).font(font(12.5))).min_size(vec2(52.0, 24.0))).clicked() {
            out.clear_sorts = true;
        }
    });
}

fn about(ui: &mut Ui) {
    heading(ui, crate::i18n::tr("关于"));
    let cfg_path = crate::config::path();
    ui.label(RichText::new(crate::tf!("SwiftView {0}  ·  所有数据只存在本机", env!("CARGO_PKG_VERSION"))).font(font(13.0)).color(t::text2()));
    ui.horizontal(|ui| {
        ui.label(RichText::new(crate::tf!("配置文件：{0}", cfg_path.display())).font(font(12.0)).color(t::text3()));
        if ui.add(Button::new(RichText::new(crate::i18n::tr("打开位置")).font(font(12.0))).min_size(vec2(0.0, 22.0))).clicked() {
            if cfg_path.exists() {
                crate::menu::reveal(&cfg_path);
            } else if let Some(d) = cfg_path.parent() {
                let _ = std::fs::create_dir_all(d);
                crate::menu::reveal(d);
            }
        }
    });
}
