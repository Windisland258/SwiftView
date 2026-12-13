//! 右侧滑出式 Metadata 抽屉：玻璃质感面板，160ms 缓出滑入。

use crate::meta::Metadata;
use crate::theme::{self as t, font};
use egui::{Align, Align2, Frame, Layout, Margin, RichText, ScrollArea, Ui};

pub const WIDTH: f32 = 384.0;

pub struct DrawerOut {
    pub toast: Option<String>,
    pub close: bool,
    /// 当前占用的宽度（点），供其他叠加层避让
    pub width: f32,
}

pub fn show(ctx: &egui::Context, open: bool, meta: Option<&Metadata>, loading: bool, subtitle: &str) -> DrawerOut {
    let mut out = DrawerOut { toast: None, close: false, width: 0.0 };
    let k = ctx.animate_bool_with_time_and_easing(egui::Id::unique("drawer-anim"), open, 0.16, egui::emath::easing::cubic_out);
    if k <= 0.0 {
        return out;
    }
    out.width = WIDTH * k;
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("meta-drawer"))
        .anchor(Align2::RIGHT_TOP, [(1.0 - k) * WIDTH, 0.0])
        .order(egui::Order::Middle)
        .interactable(open)
        .show(ctx, |ui| {
            ui.set_opacity(k);
            Frame::new()
                .fill(t::glass_strong())
                .stroke(t::hairline())
                .inner_margin(Margin { left: 20, right: 12, top: 18, bottom: 12 })
                .show(ui, |ui| {
                    ui.set_width(WIDTH - 32.0);
                    ui.set_height(screen.height() - 30.0);
                    header(ui, meta, subtitle, &mut out.close);
                    ui.add_space(10.0);
                    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        ui.set_width(WIDTH - 44.0);
                        ui.spacing_mut().item_spacing.y = 6.0;
                        match meta {
                            None if loading => {
                                ui.add_space(8.0);
                                ui.label(RichText::new(crate::i18n::tr("正在读取…")).font(font(12.5)).color(t::text3()));
                            }
                            None => {
                                ui.label(RichText::new(crate::i18n::tr("没有可显示的信息")).font(font(12.5)).color(t::text3()));
                            }
                            Some(m) => body(ui, m, &mut out.toast),
                        }
                        ui.add_space(12.0);
                    });
                });
        });
    out
}

fn header(ui: &mut Ui, meta: Option<&Metadata>, subtitle: &str, close: &mut bool) {
    ui.horizontal(|ui| {
        let title = meta
            .and_then(|m| m.path.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| crate::i18n::tr("图片信息").into());
        ui.vertical(|ui| {
            ui.set_width(WIDTH - 80.0);
            ui.add(egui::Label::new(RichText::new(title).font(font(15.0)).color(t::text())).truncate());
            if !subtitle.is_empty() {
                ui.label(RichText::new(subtitle).font(font(11.5)).color(t::text3()));
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            let b = ui.add(egui::Button::new(RichText::new("✕").font(font(12.0)).color(t::text2())).frame(false));
            if b.on_hover_text(crate::i18n::tr("关闭 (I)")).clicked() {
                *close = true;
            }
        });
    });
}

fn body(ui: &mut Ui, m: &Metadata, toast: &mut Option<String>) {
    if let Some(ai) = &m.ai {
        section(ui, crate::i18n::tr("AI 生成参数"), Some(ai.tool));
        if !ai.positive.is_empty() {
            text_block(ui, crate::i18n::tr("正向提示词"), &ai.positive, &ai.positive, toast);
        }
        if !ai.negative.is_empty() {
            text_block(ui, crate::i18n::tr("反向提示词"), &ai.negative, &ai.negative, toast);
        }
        if !ai.params.is_empty() {
            ui.add_space(2.0);
            kv_grid(ui, "ai-params", ai.params.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if pill_button(ui, crate::i18n::tr("复制全部参数")) {
                ui.ctx().copy_text(ai.raw.clone());
                *toast = Some(crate::i18n::tr("已复制全部参数").into());
            }
            if let Some((_, s)) = ai.params.iter().find(|(k, _)| k.eq_ignore_ascii_case("seed"))
                && pill_button(ui, crate::i18n::tr("复制种子"))
            {
                ui.ctx().copy_text(s.clone());
                *toast = Some(crate::i18n::tr("已复制种子").into());
            }
        });
    }

    section(ui, crate::i18n::tr("基础信息"), None);
    kv_grid(ui, "basic", m.basic.iter().filter(|(k, _)| *k != crate::i18n::tr("文件名")).map(|(k, v)| (*k, v.as_str())));
    ui.add_space(4.0);
    if pill_button(ui, crate::i18n::tr("复制文件路径")) {
        ui.ctx().copy_text(m.path.display().to_string());
        *toast = Some(crate::i18n::tr("已复制文件路径").into());
    }

    if !m.video.is_empty() {
        section(ui, crate::i18n::tr("视频流"), None);
        kv_grid(ui, "video", m.video.iter().map(|(k, v)| (*k, v.as_str())));
    }
    if !m.audio.is_empty() {
        section(ui, crate::i18n::tr("音频流"), None);
        kv_grid(ui, "audio", m.audio.iter().map(|(k, v)| (*k, v.as_str())));
    }

    if !m.exif.is_empty() {
        section(ui, crate::i18n::tr("拍摄参数"), None);
        kv_grid(ui, "exif", m.exif.iter().map(|(k, v)| (*k, v.as_str())));
    }

    if !m.texts.is_empty() {
        section(ui, crate::i18n::tr("其他文本"), None);
        for (k, v) in &m.texts {
            let shown = if v.chars().count() > 1500 {
                crate::tf!("{0}…\n（共 {1} 字符，复制可得完整内容）", truncate(v, 1500), v.chars().count())
            } else {
                v.clone()
            };
            text_block(ui, k, &shown, v, toast);
        }
    }
}

fn section(ui: &mut Ui, title: &str, badge: Option<&str>) {
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).font(font(11.5)).color(t::text3()));
        if let Some(b) = badge {
            Frame::new().fill(t::accent().gamma_multiply(0.16)).corner_radius(t::R_PILL).inner_margin(Margin::symmetric(7, 1)).show(ui, |ui| {
                ui.label(RichText::new(b).font(font(11.0)).color(t::accent()));
            });
        }
    });
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(r.x_range(), r.top() + 2.0, t::hairline());
    ui.add_space(8.0);
}

fn kv_grid<'a>(ui: &mut Ui, id: &str, items: impl Iterator<Item = (&'a str, &'a str)>) {
    egui::Grid::new(id).num_columns(2).min_col_width(68.0).spacing([14.0, 7.0]).show(ui, |ui| {
        for (k, v) in items {
            ui.label(RichText::new(k).font(font(12.5)).color(t::text3()));
            ui.add(egui::Label::new(RichText::new(v).font(font(12.5)).color(t::text())).wrap());
            ui.end_row();
        }
    });
}

fn text_block(ui: &mut Ui, title: &str, shown: &str, full: &str, toast: &mut Option<String>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).font(font(12.0)).color(t::text2()));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(egui::Button::new(RichText::new(crate::i18n::tr("复制")).font(font(11.5)).color(t::accent())).frame(false)).clicked() {
                ui.ctx().copy_text(full.to_string());
                *toast = Some(crate::tf!("已复制{0}", title));
            }
        });
    });
    Frame::new().fill(t::fill_soft()).stroke(t::hairline()).corner_radius(t::r_sm()).inner_margin(Margin::same(10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::Label::new(RichText::new(shown).font(font(12.5)).color(t::text()).line_height(Some(19.0))).wrap().selectable(true));
    });
    ui.add_space(6.0);
}

fn pill_button(ui: &mut Ui, s: &str) -> bool {
    ui.add(egui::Button::new(RichText::new(s).font(font(12.0)).color(t::text2())).fill(t::fill_soft()).stroke(t::hairline()).corner_radius(t::R_PILL))
        .clicked()
}

fn truncate(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}
