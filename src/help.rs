//! 快捷键一览（F1）：只列当前界面能用的键，按分组两栏排开；鼠标手势放在最后。
//! 键位跟随用户在设置里改过的绑定。

use crate::keymap::{self as k, Keymap};
use crate::theme::{self as t, font};
use egui::{RichText, Ui, vec2};

#[derive(Default)]
pub struct HelpOut {
    pub close: bool,
    pub open_settings: bool,
}

/// `scope`：浏览 B / 看图片 I / 看视频 V
pub fn show(ctx: &egui::Context, km: &Keymap, scope: u8) -> HelpOut {
    let mut out = HelpOut::default();
    let title = match scope {
        k::B => crate::i18n::tr("快捷键 · 浏览"),
        k::V => crate::i18n::tr("快捷键 · 视频"),
        _ => crate::i18n::tr("快捷键 · 看图"),
    };
    // 当前界面可用的分组及其条目
    // 当前界面最常用的分组排前面
    let first: &[&str] = match scope {
        k::B => &["浏览"],
        k::V => &["视频播放", "截图与标记", "快剪"],
        _ => &["图片", "看图"],
    };
    let order = first.iter().chain(k::GROUPS.iter().filter(|g| !first.contains(g)));
    let groups: Vec<(&str, Vec<&k::Def>)> = order
        .map(|g| (*g, k::DEFS.iter().filter(|d| d.group == *g && d.scope & scope != 0 && km.binds.get(&d.act).is_some_and(|v| !v.is_empty())).collect::<Vec<_>>()))
        .filter(|(_, v)| !v.is_empty())
        .collect();
    let mouse: &[(&str, &str)] = match scope {
        k::B => &[("打开", "双击"), ("多选", "Ctrl / Shift + 单击"), ("缩略图大小", "Ctrl + 滚轮"), ("拖出到其他软件", "拖动缩略图"), ("拖入：复制到此处", "按住 Shift = 移动"), ("后退 / 前进", "鼠标侧键")],
        k::V => &[("播放 / 暂停", "单击画面"), ("全屏", "双击画面"), ("音量", "滚轮"), ("缩放", "Ctrl + 滚轮"), ("预览某一刻", "悬停进度条")],
        _ => &[("缩放", "滚轮"), ("按住看 1:1", "按住左键拖动"), ("平移", "放大后拖动"), ("适应窗口 / 回浏览", "双击"), ("更多操作", "右键")],
    };

    let modal = egui::Modal::new(egui::Id::unique("help-modal"))
        .frame(egui::Frame::new().fill(t::dialog()).stroke(t::hairline()).corner_radius(t::r_md()).inner_margin(egui::Margin::same(22)))
        .show(ctx, |ui| {
            ui.set_width(660.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).font(font(17.0)).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::browser::icons::button(ui, crate::browser::icons::Icon::Close, vec2(28.0, 28.0), "", false).clicked() {
                        out.close = true;
                    }
                });
            });
            ui.add_space(6.0);
            ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), t::hairline());
            ui.add_space(4.0);
            let h = (ctx.content_rect().height() - 190.0).clamp(220.0, 600.0);
            egui::ScrollArea::vertical().max_height(h).auto_shrink([false, true]).show(ui, |ui| {
                // 两栏：分组按条目数尽量平均分到左右
                let total: usize = groups.iter().map(|(_, v)| v.len() + 2).sum::<usize>() + mouse.len() + 2;
                let mut left = Vec::new();
                let mut right = Vec::new();
                let mut acc = 0;
                for g in &groups {
                    if acc * 2 < total { left.push(g) } else { right.push(g) }
                    acc += g.1.len() + 2;
                }
                ui.columns(2, |cols| {
                    for g in left {
                        group(&mut cols[0], g.0, g.1.iter().map(|d| (crate::i18n::tr(d.label).to_string(), keys_of(km, d.act))));
                    }
                    for g in right {
                        group(&mut cols[1], g.0, g.1.iter().map(|d| (crate::i18n::tr(d.label).to_string(), keys_of(km, d.act))));
                    }
                    let col = if acc * 2 < total { 0 } else { 1 };
                    group(&mut cols[col], "鼠标", mouse.iter().map(|(a, b)| (crate::i18n::tr(a).to_string(), vec![crate::i18n::tr(b).to_string()])));
                });
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(crate::i18n::tr("所有快捷键都可以在 设置 → 快捷键 里修改")).font(font(12.5)).color(t::text3()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let b = egui::Button::new(RichText::new(crate::i18n::tr("去修改")).font(font(13.0))).min_size(vec2(72.0, 28.0));
                    if ui.add(b).clicked() {
                        out.open_settings = true;
                    }
                });
            });
        });
    if modal.should_close() {
        out.close = true;
    }
    out
}

fn keys_of(km: &Keymap, act: k::Act) -> Vec<String> {
    km.binds.get(&act).map(|v| v.iter().map(|c| c.label()).collect()).unwrap_or_default()
}

fn group(ui: &mut Ui, name: &str, rows: impl Iterator<Item = (String, Vec<String>)>) {
    ui.add_space(8.0);
    ui.label(RichText::new(crate::i18n::tr(name)).font(font(12.0)).color(t::text3()));
    ui.add_space(2.0);
    for (label, keys) in rows {
        ui.horizontal(|ui| {
            ui.set_min_height(24.0);
            ui.label(RichText::new(label).font(font(13.0)).color(t::text()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for key in keys.iter().rev() {
                    egui::Frame::new()
                        .fill(t::fill_soft())
                        .stroke(t::hairline())
                        .corner_radius(egui::CornerRadius::same(5))
                        .inner_margin(egui::Margin::symmetric(6, 1))
                        .show(ui, |ui| ui.label(RichText::new(key).font(font(12.0)).color(t::text2())));
                }
            });
        });
    }
}
