//! 看图界面的悬浮按钮：右上角关闭、左右两侧翻页箭头。
//! 鼠标移动时淡入，静止 2 秒后淡出；悬停在按钮上时保持显示。

use crate::theme as t;
use egui::{Color32, CornerRadius, CursorIcon, Order, Rect, Sense, Shape, Stroke, pos2, vec2};

/// 鼠标静止多久后开始淡出（秒）
pub const IDLE_S: f32 = 2.0;
const FADE_S: f32 = 0.3;

const CLOSE_D: f32 = 34.0;
const ARROW: egui::Vec2 = vec2(44.0, 84.0);
const MARGIN: f32 = 14.0;

#[derive(Default)]
pub struct NavOut {
    pub close: bool,
    pub prev: bool,
    pub next: bool,
    /// 指针停在某个按钮上（保持显示）
    pub hovered: bool,
}

pub struct NavIn {
    pub alpha: f32,
    pub right_inset: f32,
    pub bottom_inset: f32,
    pub can_prev: bool,
    pub can_next: bool,
}

/// 由鼠标静止时间算透明度
pub fn alpha(idle_s: f32, hovered: bool) -> f32 {
    if hovered { 1.0 } else { (1.0 - (idle_s - IDLE_S) / FADE_S).clamp(0.0, 1.0) }
}

fn ease(x: f32) -> f32 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
}

pub fn show(ctx: &egui::Context, n: &NavIn) -> NavOut {
    let mut out = NavOut::default();
    if n.alpha <= 0.0 {
        return out;
    }
    let a = ease(n.alpha);
    let full = ctx.content_rect();
    let area = Rect::from_min_max(full.min, pos2(full.max.x - n.right_inset, full.max.y - n.bottom_inset));

    // ── 关闭按钮：右上角圆形玻璃底，悬停变红 ──
    let close_rect = Rect::from_min_size(pos2(area.right() - MARGIN - CLOSE_D, area.top() + MARGIN), vec2(CLOSE_D, CLOSE_D));
    let (clicked, hovered) = button(ctx, "nav-close", close_rect, |p, r, hov| {
        let c = r.center();
        let fill = if hov { Color32::from_rgb(214, 52, 40) } else { t::glass_strong() };
        p.circle_filled(c, CLOSE_D / 2.0, t::with_alpha(fill, if hov { a } else { a * 0.9 }));
        if !hov {
            p.circle_stroke(c, CLOSE_D / 2.0 - 0.5, Stroke::new(1.0, t::with_alpha(t::hairline_color(), a)));
        }
        let col = t::with_alpha(if hov { Color32::WHITE } else { t::text() }, a);
        let k = 5.2;
        let st = Stroke::new(1.6, col);
        p.line_segment([c + vec2(-k, -k), c + vec2(k, k)], st);
        p.line_segment([c + vec2(k, -k), c + vec2(-k, k)], st);
    });
    out.close = clicked;
    out.hovered |= hovered;

    // ── 翻页箭头：左右边缘垂直居中的半透明圆角条 ──
    let cy = area.center().y;
    let arrows = [
        (n.can_prev, "nav-prev", Rect::from_min_size(pos2(area.left() + MARGIN, cy - ARROW.y / 2.0), ARROW), -1.0),
        (n.can_next, "nav-next", Rect::from_min_size(pos2(area.right() - MARGIN - ARROW.x, cy - ARROW.y / 2.0), ARROW), 1.0),
    ];
    for (enabled, id, rect, dir) in arrows {
        if !enabled {
            continue;
        }
        let (clicked, hovered) = button(ctx, id, rect, |p, r, hov| {
            let fill = t::with_alpha(t::glass_strong(), a * if hov { 0.92 } else { 0.5 });
            p.rect_filled(r, CornerRadius::same(14), fill);
            if hov {
                p.rect_stroke(r, CornerRadius::same(14), Stroke::new(1.0, t::with_alpha(t::hairline_color(), a)), egui::StrokeKind::Inside);
            }
            let c = r.center();
            let col = t::with_alpha(t::text(), a * if hov { 1.0 } else { 0.78 });
            let (w, h) = (5.5 * dir, 10.0);
            p.add(Shape::line(vec![c + vec2(-w * 0.5, -h), c + vec2(w * 0.5, 0.0), c + vec2(-w * 0.5, h)], Stroke::new(2.2, col)));
        });
        if clicked {
            if dir < 0.0 {
                out.prev = true;
            } else {
                out.next = true;
            }
        }
        out.hovered |= hovered;
    }
    out
}

/// 固定位置的可点击区域；返回 (单击, 悬停)
fn button(ctx: &egui::Context, id: &str, rect: Rect, paint: impl FnOnce(&egui::Painter, Rect, bool)) -> (bool, bool) {
    let mut res = (false, false);
    egui::Area::new(egui::Id::unique(id))
        .order(Order::Foreground)
        .fixed_pos(rect.min)
        .constrain(false)
        .show(ctx, |ui| {
            let (r, resp) = ui.allocate_exact_size(rect.size(), Sense::click());
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            let hov = resp.hovered() || resp.is_pointer_button_down_on();
            paint(ui.painter(), r, hov);
            res = (resp.clicked(), hov);
        });
    res
}
