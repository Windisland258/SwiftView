//! 对比模式：2~4 张图并排，缩放 / 平移 / 长按 1:1 全部同步。
//!
//! 同步规则：所有格子用同一个“像素倍率”（1:1 就是都 1:1）和同一个“相对中心点”（0~1），
//! 所以分辨率不同的图也会对准同一个部位。没放大时每格各自适应。
//! 坐标：布局用 egui 点，视图计算用物理像素（与 gpu/image.rs 一致）。

use crate::browser::icons::{self, Icon};
use crate::theme::{self as t, font};
use crate::view::{MAX_SCALE, MIN_SCALE, fit_scale, V2};
use egui::{Align, Color32, CornerRadius, Frame, Id, Key, Layout, Margin, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use std::path::PathBuf;

pub const TOP_H: f32 = 44.0;
const GAP: f32 = 2.0;

pub struct Compare {
    pub cells: Vec<PathBuf>,
    pub sel: usize,
    /// None = 每格各自适应；Some(s) = 统一的像素倍率（物理像素 / 图片像素）
    pub zoom: Option<f32>,
    /// 统一的相对中心点（0~1）
    pub center: [f32; 2],
    /// 长按 1:1：(格子, 松手后恢复的 zoom, center)
    hold: Option<(usize, Option<f32>, [f32; 2])>,
}

pub struct CellInfo {
    pub name: String,
    /// 图片尺寸（还没解码完为 None）
    pub dims: Option<V2>,
    pub picked: bool,
    pub error: Option<String>,
}

pub enum Out {
    Exit,
    Open(usize),
    Trash(usize),
    Remove(usize),
    Pick(usize),
    Undo,
    DragWindow,
    ToggleMax,
    Minimize,
    Close,
}

/// 2 张左右、3 张一排（竖屏时上下）、4 张田字格。返回各格矩形（与 area 同单位）
pub fn layout(n: usize, area: Rect) -> Vec<Rect> {
    let (cols, rows) = match n {
        0 | 1 => (1, 1),
        2 if area.width() >= area.height() => (2, 1),
        2 => (1, 2),
        3 if area.width() >= area.height() * 1.2 => (3, 1),
        3 => (1, 3),
        _ => (2, 2),
    };
    let w = (area.width() - GAP * (cols as f32 - 1.0)) / cols as f32;
    let h = (area.height() - GAP * (rows as f32 - 1.0)) / rows as f32;
    (0..n.max(1))
        .take(n)
        .map(|i| {
            let (c, r) = (i % cols, i / cols);
            Rect::from_min_size(pos2(area.left() + c as f32 * (w + GAP), area.top() + r as f32 * (h + GAP)), vec2(w, h))
        })
        .collect()
}

/// 浏览区（去掉顶栏）的矩形，单位：点
pub fn area(screen: Rect) -> Rect {
    Rect::from_min_max(pos2(screen.left(), screen.top() + TOP_H), screen.max)
}

impl Compare {
    pub fn new(cells: Vec<PathBuf>) -> Self {
        Self { cells, sel: 0, zoom: None, center: [0.5, 0.5], hold: None }
    }

    pub fn reset(&mut self) {
        self.zoom = None;
        self.center = [0.5, 0.5];
        self.hold = None;
    }

    pub fn remove(&mut self, i: usize) {
        if i < self.cells.len() {
            self.cells.remove(i);
            self.hold = None;
            if self.sel >= self.cells.len() {
                self.sel = self.cells.len().saturating_sub(1);
            }
        }
    }

    pub fn remove_path(&mut self, p: &std::path::Path) {
        if let Some(i) = self.cells.iter().position(|c| c == p) {
            self.remove(i);
        }
    }

    /// 某格的视图：(图片左上角相对格子左上角的位置, 倍率)。cell / 返回值均为物理像素
    pub fn view(&self, cell: V2, img: V2) -> ([f32; 2], f32) {
        let fit = fit_scale(img, cell);
        let s = self.zoom.unwrap_or(fit);
        let c = if self.zoom.is_some() { self.center } else { [0.5, 0.5] };
        let (w, h) = (img.x * s, img.y * s);
        // 放大后比格子小的方向居中
        // 放大后不露出空白（和单张看图一样）
        let ox = if w <= cell.x { (cell.x - w) / 2.0 } else { (cell.x / 2.0 - c[0] * w).clamp(cell.x - w, 0.0) };
        let oy = if h <= cell.y { (cell.y - h) / 2.0 } else { (cell.y / 2.0 - c[1] * h).clamp(cell.y - h, 0.0) };
        ([ox, oy], s)
    }

    /// 让图片坐标 u 落在格内位置 p（物理像素）上时的中心点
    fn center_for(u: V2, p: V2, cell: V2, img: V2, s: f32) -> [f32; 2] {
        let cx = (u.x * s - p.x + cell.x / 2.0) / (img.x * s);
        let cy = (u.y * s - p.y + cell.y / 2.0) / (img.y * s);
        [cx.clamp(0.0, 1.0), cy.clamp(0.0, 1.0)]
    }

    /// 以格内位置 p 为锚点缩放
    pub fn zoom_at(&mut self, cell: V2, img: V2, p: V2, factor: f32) {
        let (o, s) = self.view(cell, img);
        let u = V2::new((p.x - o[0]) / s, (p.y - o[1]) / s);
        let ns = (s * factor).clamp(MIN_SCALE, MAX_SCALE);
        if factor < 1.0 && ns <= fit_scale(img, cell) * 1.0001 {
            self.zoom = None; // 缩回适应窗口
            return;
        }
        self.center = Self::center_for(u, p, cell, img, ns);
        self.zoom = Some(ns);
        self.clamp_center(cell, img, ns);
    }

    fn pan(&mut self, cell: V2, img: V2, d: V2) {
        if let Some(s) = self.zoom {
            self.center[0] -= d.x / (img.x * s);
            self.center[1] -= d.y / (img.y * s);
            self.clamp_center(cell, img, s);
        }
    }

    /// 中心点限制在“刚好不露空白”的范围内（以当前操作的这一格为准），拖回来时不会有空行程
    fn clamp_center(&mut self, cell: V2, img: V2, s: f32) {
        for (k, (cv, iv)) in [(cell.x, img.x), (cell.y, img.y)].into_iter().enumerate() {
            let half = cv / (2.0 * iv * s);
            self.center[k] = if half >= 0.5 { 0.5 } else { self.center[k].clamp(half, 1.0 - half) };
        }
    }

    /// 长按：把适应视图里指着的那个像素放到指针下，以 hold_scale 显示（移动鼠标 = 扫视整图）
    fn hold_at(&mut self, cell: V2, img: V2, p: V2, hold_scale: f32) {
        let fit = fit_scale(img, cell);
        let o = [(cell.x - img.x * fit) / 2.0, (cell.y - img.y * fit) / 2.0];
        let u = V2::new(((p.x - o[0]) / fit).clamp(0.0, img.x), ((p.y - o[1]) / fit).clamp(0.0, img.y));
        self.center = Self::center_for(u, p, cell, img, hold_scale);
        self.zoom = Some(hold_scale);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn ui(root: &mut Ui, st: &mut Compare, info: &[CellInfo], keymap: &crate::keymap::Keymap, hold_scale: f32, modal: bool, maximized: bool) -> Vec<Out> {
    let ctx = root.ctx().clone();
    let ppp = ctx.pixels_per_point();
    let mut out = Vec::new();
    let n = st.cells.len();

    // ── 顶栏 ──
    egui::Panel::top("cmp-top")
        .exact_size(TOP_H)
        .frame(Frame::new().fill(t::side()).inner_margin(Margin { left: 10, right: 0, top: 0, bottom: 0 }))
        .show_separator_line(false)
        .show(root, |ui| {
            let full = ui.max_rect();
            let drag = ui.interact(full, Id::unique("cmp-titlebar"), Sense::click_and_drag());
            if drag.drag_started() {
                out.push(Out::DragWindow);
            }
            if drag.double_clicked() {
                out.push(Out::ToggleMax);
            }
            ui.painter().hline(full.x_range(), full.bottom() - 0.5, t::hairline());
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if icons::button(ui, Icon::Back, vec2(32.0, 32.0), crate::i18n::tr("返回浏览  Esc"), false).clicked() {
                    out.push(Out::Exit);
                }
                ui.add_space(6.0);
                ui.label(RichText::new(crate::i18n::tr("对比")).font(font(14.0)).color(t::text()));
                ui.label(RichText::new(crate::tf!("{0} 张  ·  缩放与位置同步", n)).font(font(12.5)).color(t::text3()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let wb = vec2(46.0, TOP_H);
                    if icons::button(ui, Icon::Close, wb, "", true).clicked() {
                        out.push(Out::Close);
                    }
                    if icons::button(ui, if maximized { Icon::Restore } else { Icon::Max }, wb, "", false).clicked() {
                        out.push(Out::ToggleMax);
                    }
                    if icons::button(ui, Icon::Min, wb, "", false).clicked() {
                        out.push(Out::Minimize);
                    }
                    ui.add_space(14.0);
                    let pick = keymap.hint(crate::keymap::Act::Pick);
                    let hints = [(crate::i18n::tr("滚轮"), crate::i18n::tr("缩放")), (crate::i18n::tr("按住"), crate::i18n::tr("看 1:1")), ("1-4", crate::i18n::tr("选择")), (pick.as_str(), crate::i18n::tr("精选")), ("Del", crate::i18n::tr("删除")), ("Enter", crate::i18n::tr("单独看"))];
                    for (k, v) in hints.iter().rev() {
                        ui.label(RichText::new(*v).font(font(12.0)).color(t::text3()));
                        ui.add_space(4.0);
                        keycap(ui, k);
                        ui.add_space(12.0);
                    }
                });
            });
        });

    // ── 格子（透明面板：图片由 GPU 先画在下面） ──
    let area = area(ctx.content_rect());
    let rects = layout(n, area);
    egui::CentralPanel::default().frame(Frame::NONE).show(root, |ui| {
        let p = ui.painter().clone();
        // 滚轮格数（不带 Ctrl；Ctrl+滚轮由 egui 换成 zoom_delta）
        let scroll: f32 = ui.input(|i| {
            i.raw
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::MouseWheel { unit, delta, modifiers, .. } if !modifiers.command => Some(match unit {
                        egui::MouseWheelUnit::Line => delta.y,
                        egui::MouseWheelUnit::Point => delta.y / 50.0,
                        egui::MouseWheelUnit::Page => delta.y * 3.0,
                    }),
                    _ => None,
                })
                .sum()
        });
        let zoom_delta = ui.input(|i| i.zoom_delta());
        let pointer = ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()));
        let down = ui.input(|i| i.pointer.primary_down());
        for (i, r) in rects.iter().enumerate() {
            let resp = ui.interact(*r, Id::unique(("cmp-cell", i)), Sense::click_and_drag());
            let cell = V2::new(r.width() * ppp, r.height() * ppp);
            let local = |q: egui::Pos2| V2::new((q.x - r.left()) * ppp, (q.y - r.top()) * ppp);
            let dims = info.get(i).and_then(|c| c.dims);
            if let Some(img) = dims {
                // 滚轮 / Ctrl+滚轮 / 触控板捏合：以指针为锚点同步缩放
                if resp.hovered()
                    && let Some(q) = pointer
                {
                    let mut f = 1.0;
                    if scroll != 0.0 {
                        f = 1.2f32.powf(scroll.clamp(-3.0, 3.0));
                    } else if zoom_delta != 1.0 {
                        f = zoom_delta;
                    }
                    if f != 1.0 && st.hold.is_none() {
                        st.zoom_at(cell, img, local(q), f);
                        st.sel = i;
                    }
                }
                // 按下：适应状态 → 长按 1:1；已放大 → 拖动平移
                if resp.is_pointer_button_down_on() && st.hold.is_none() && st.zoom.is_none() && resp.drag_delta() == egui::Vec2::ZERO {
                    if let Some(q) = pointer {
                        st.hold = Some((i, st.zoom, st.center));
                        st.hold_at(cell, img, local(q), hold_scale);
                        st.sel = i;
                    }
                } else if let Some((hi, _, _)) = st.hold {
                    if hi == i
                        && let Some(q) = pointer
                    {
                        st.hold_at(cell, img, local(q), hold_scale);
                    }
                } else if resp.dragged() {
                    let d = resp.drag_delta() * ppp;
                    st.pan(cell, img, V2::new(d.x, d.y));
                }
            }
            if resp.clicked() || resp.drag_started() {
                st.sel = i;
            }
            if resp.double_clicked() {
                out.push(Out::Open(i));
            }
            if st.zoom.is_some() && st.hold.is_none() {
                resp.on_hover_cursor(egui::CursorIcon::Grab);
            }
        }
        if !down && let Some((_, z, c)) = st.hold.take() {
            st.zoom = z;
            st.center = c;
        }

        // ── 叠加：边框、标签、精选旗、加载状态 ──
        for (i, r) in rects.iter().enumerate() {
            let Some(c) = info.get(i) else { continue };
            let selected = i == st.sel && n > 1;
            p.rect_stroke(*r, CornerRadius::ZERO, Stroke::new(1.0, t::hairline_color()), egui::StrokeKind::Inside);
            if selected {
                p.rect_stroke(r.shrink(1.0), CornerRadius::ZERO, Stroke::new(2.0, t::accent()), egui::StrokeKind::Inside);
            }
            if c.picked {
                icons::flag_badge(&p, r.left_top() + vec2(22.0, 22.0), 11.0);
            }
            // 底部标签：序号 · 文件名 · 尺寸 · 倍率
            let mut job = egui::text::LayoutJob::default();
            let f = font(12.0);
            job.append(&c.name, 0.0, egui::TextFormat::simple(f.clone(), t::text()));
            if let Some(img) = c.dims {
                let s = st.view(V2::new(r.width() * ppp, r.height() * ppp), img).1;
                job.append(&format!("   {} × {}   {:.0}%", img.x as u32, img.y as u32, s * 100.0), 0.0, egui::TextFormat::simple(f.clone(), t::text2()));
            }
            job.wrap = egui::text::TextWrapping::truncate_at_width((r.width() - 70.0).max(40.0));
            let g = ctx.fonts_mut(|fo| fo.layout_job(job));
            let pad = vec2(10.0, 5.0);
            let num = 18.0;
            let size = g.size() + pad * 2.0 + vec2(num + 6.0, 0.0);
            let pill = Rect::from_min_size(pos2(r.left() + 10.0, r.bottom() - 10.0 - size.y), size);
            p.rect(pill, t::R_PILL, t::glass(), t::hairline(), egui::StrokeKind::Inside);
            let nc = pos2(pill.left() + pad.x + num / 2.0 - 2.0, pill.center().y);
            p.circle_filled(nc, num / 2.0, if selected { t::accent() } else { t::fill_hover() });
            p.text(nc, egui::Align2::CENTER_CENTER, (i + 1).to_string(), font(11.0), if selected { t::on_accent() } else { t::text2() });
            p.galley(pos2(nc.x + num / 2.0 + 6.0, pill.top() + pad.y), g, t::text());
            if let Some(e) = &c.error {
                p.text(r.center(), egui::Align2::CENTER_CENTER, crate::tf!("无法显示：{0}", e), font(13.0), t::warn());
            } else if c.dims.is_none() {
                p.text(r.center(), egui::Align2::CENTER_CENTER, crate::i18n::tr("正在加载…"), font(13.0), t::text3());
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
    });

    // ── 键盘 ──
    if !modal && !egui::Popup::is_any_open(&ctx) {
        let keys: Vec<(Key, egui::Modifiers)> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                    _ => None,
                })
                .collect()
        });
        for (key, m) in keys {
            let pick = crate::keymap::Chord::from_egui(key, m).and_then(|c| keymap.lookup(c, crate::keymap::I)) == Some(crate::keymap::Act::Pick);
            let sel_img = info.get(st.sel).and_then(|c| c.dims);
            let sel_cell = rects.get(st.sel).map(|r| V2::new(r.width() * ppp, r.height() * ppp));
            match key {
                _ if pick && n > 0 => out.push(Out::Pick(st.sel)),
                Key::Escape | Key::C if !m.command => out.push(Out::Exit),
                Key::Enter if n > 0 => out.push(Out::Open(st.sel)),
                Key::Num1 | Key::Num2 | Key::Num3 | Key::Num4 if !m.any() => {
                    let k = key as usize - Key::Num1 as usize;
                    if k < n {
                        st.sel = k;
                    }
                }
                Key::ArrowLeft | Key::ArrowUp if n > 0 => st.sel = (st.sel + n - 1) % n,
                Key::ArrowRight | Key::ArrowDown | Key::Tab if n > 0 => st.sel = (st.sel + 1) % n,
                Key::Delete | Key::X if n > 0 && !m.command => out.push(Out::Trash(st.sel)),
                Key::Backspace if n > 0 => out.push(Out::Remove(st.sel)),
                Key::Num0 | Key::R if !m.any() => st.reset(),
                Key::Z if m.command => out.push(Out::Undo),
                Key::Equals | Key::Plus | Key::Minus => {
                    if let (Some(img), Some(cell)) = (sel_img, sel_cell) {
                        let f = if key == Key::Minus { 1.0 / 1.2 } else { 1.2 };
                        st.zoom_at(cell, img, V2::new(cell.x / 2.0, cell.y / 2.0), f);
                    }
                }
                _ => {}
            }
        }
    }
    let _ = Color32::TRANSPARENT;
    out
}

fn keycap(ui: &mut Ui, k: &str) {
    let g = ui.painter().layout_no_wrap(k.to_string(), font(11.0), t::text2());
    let (r, _) = ui.allocate_exact_size(vec2(g.size().x + 10.0, 18.0), Sense::hover());
    ui.painter().rect(r, CornerRadius::same(4), t::fill_soft(), t::hairline(), egui::StrokeKind::Inside);
    ui.painter().galley(r.center() - g.size() / 2.0, g, t::text2());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_relative_center_for_different_resolutions() {
        let mut c = Compare::new(vec![]);
        let cell = V2::new(800.0, 600.0);
        let big = V2::new(8000.0, 6000.0);
        let small = V2::new(4000.0, 3000.0);
        // 在大图格子中心放大到 1:1
        c.zoom_at(cell, big, V2::new(400.0, 300.0), 100.0);
        assert!(c.zoom.is_some());
        let (o1, s1) = c.view(cell, big);
        let (o2, s2) = c.view(cell, small);
        assert_eq!(s1, s2);
        // 两张图格子中心对应的相对位置一样
        let r1 = ((400.0 - o1[0]) / s1) / big.x;
        let r2 = ((400.0 - o2[0]) / s2) / small.x;
        assert!((r1 - r2).abs() < 1e-4);
    }

    #[test]
    fn zoom_out_returns_to_fit() {
        let mut c = Compare::new(vec![]);
        let cell = V2::new(800.0, 600.0);
        let img = V2::new(4000.0, 3000.0);
        c.zoom_at(cell, img, V2::new(100.0, 100.0), 2.0);
        assert!(c.zoom.is_some());
        c.zoom_at(cell, img, V2::new(100.0, 100.0), 0.1);
        assert!(c.zoom.is_none());
    }

    #[test]
    fn layout_counts() {
        let a = Rect::from_min_size(pos2(0.0, 0.0), vec2(1600.0, 900.0));
        assert_eq!(layout(2, a).len(), 2);
        assert_eq!(layout(4, a)[3].min, pos2(801.0, 451.0));
    }
}
