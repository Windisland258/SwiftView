//! 叠加层：角落 HUD、Toast、缩放提示、加载条、空状态与错误卡片。
//! 全部用 layer painter 绘制（不拦截鼠标），淡入淡出由时间戳计算。

use crate::theme::{self as t, font};
use egui::{Align2, LayerId, Order, Pos2, Rect, Shape, Stroke, pos2, vec2};
use std::time::{Duration, Instant};

pub struct Toast {
    pub text: String,
    pub start: Instant,
    pub until: Instant,
}

impl Toast {
    pub fn new(text: impl Into<String>) -> Self {
        let now = Instant::now();
        Self { text: text.into(), start: now, until: now + Duration::from_millis(2000) }
    }
    fn alpha(&self, now: Instant) -> f32 {
        let fin = (now.saturating_duration_since(self.start).as_secs_f32() / 0.14).min(1.0);
        let fout = (self.until.saturating_duration_since(now).as_secs_f32() / 0.28).min(1.0);
        ease(fin.min(fout))
    }
}

pub struct HudInfo {
    pub name: String,
    pub dims: Option<(u32, u32)>,
    pub size: Option<u64>,
    pub zoom: Option<f32>,
    pub counter: String,
    pub extra: Option<String>,
    pub picked: bool,
}

pub struct Overlay<'a> {
    pub hud: Option<HudInfo>,
    pub toast: Option<&'a Toast>,
    /// (缩放比例, 触发时间)
    pub zoom_badge: Option<(f32, Instant)>,
    pub loading: bool,
    pub empty: bool,
    pub error: Option<(String, String)>,
    /// 右侧抽屉占用的宽度（HUD/Toast 避让）
    pub right_inset: f32,
    /// 底部被视频控制条占用的高度
    pub bottom_inset: f32,
}

fn ease(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    1.0 - (1.0 - x).powi(3)
}

pub fn draw(ctx: &egui::Context, o: &Overlay) {
    let painter = ctx.layer_painter(LayerId::new(Order::Foreground, egui::Id::unique("hud")));
    let full = ctx.content_rect();
    let screen = Rect::from_min_max(full.min, pos2(full.max.x - o.right_inset, full.max.y - o.bottom_inset));
    let now = Instant::now();
    let mut animating = false;

    // ── 加载条：顶部 2px 细线，左右往返 ──
    if o.loading {
        let w = screen.width();
        let phase = (ctx.input(|i| i.time) as f32 * 0.9).fract();
        let seg = w * 0.28;
        let x = screen.left() - seg + (w + seg) * ease(phase);
        let r = Rect::from_min_size(pos2(x, screen.top()), vec2(seg, 2.0)).intersect(screen);
        painter.rect_filled(r, 0.0, t::accent().gamma_multiply(0.85));
        animating = true;
    }

    // ── 角落 HUD：文件名高亮，其余次要色，细点分隔 ──
    if let Some(h) = &o.hud {
        let mut job = egui::text::LayoutJob::default();
        let f = font(12.0);
        let sep = |job: &mut egui::text::LayoutJob| job.append("   ·   ", 0.0, egui::TextFormat::simple(f.clone(), t::text3()));
        job.append(&h.name, 0.0, egui::TextFormat::simple(f.clone(), t::text()));
        let mut parts: Vec<String> = Vec::new();
        if let Some((w, hh)) = h.dims {
            parts.push(format!("{w} × {hh}"));
        }
        if let Some(s) = h.size {
            parts.push(crate::util::format_size(s));
        }
        if let Some(z) = h.zoom {
            parts.push(format!("{:.0}%", z * 100.0));
        }
        if !h.counter.is_empty() {
            parts.push(h.counter.clone());
        }
        if let Some(e) = &h.extra {
            parts.push(e.clone());
        }
        for p in parts {
            sep(&mut job);
            job.append(&p, 0.0, egui::TextFormat::simple(f.clone(), t::text2()));
        }
        let galley = ctx.fonts_mut(|fo| fo.layout_job(job));
        let pad = vec2(12.0, 6.0);
        let flag_w = if h.picked { 18.0 } else { 0.0 };
        let size = galley.size() + pad * 2.0 + vec2(flag_w, 0.0);
        let pos = pos2(screen.left() + 14.0, screen.bottom() - 14.0 - size.y);
        let rect = Rect::from_min_size(pos, size);
        painter.rect(rect, t::R_PILL, t::glass(), t::hairline(), egui::StrokeKind::Inside);
        if h.picked {
            crate::browser::icons::flag(&painter, pos2(pos.x + pad.x + 6.0, rect.center().y), 14.0, crate::browser::icons::PICK);
        }
        painter.galley(pos + pad + vec2(flag_w, 0.0), galley, t::text());
    }

    // ── 缩放提示：画面中央大号百分比，停留 0.6s 后淡出 ──
    if let Some((z, at)) = o.zoom_badge {
        let age = now.saturating_duration_since(at).as_secs_f32();
        let a = if age < 0.6 { 1.0 } else { 1.0 - ((age - 0.6) / 0.35) };
        if a > 0.0 {
            let galley = painter.layout_no_wrap(format!("{:.0}%", z * 100.0), font(22.0), t::with_alpha(t::text(), a));
            let pad = vec2(18.0, 8.0);
            let size = galley.size() + pad * 2.0;
            let pos = screen.center() - size / 2.0;
            painter.rect(Rect::from_min_size(pos, size), t::r_md(), t::with_alpha(t::glass(), a), Stroke::new(1.0, t::with_alpha(t::hairline_color(), a)), egui::StrokeKind::Inside);
            painter.galley(pos + pad, galley, t::text());
            animating = true;
        }
    }

    // ── 空状态 ──
    if o.empty {
        let c = screen.center();
        painter.text(c + vec2(0.0, -64.0), Align2::CENTER_CENTER, "SwiftView", font(30.0), t::text());
        painter.text(c + vec2(0.0, -30.0), Align2::CENTER_CENTER, crate::i18n::tr("极速看图"), font(13.0), t::text3());
        let hints = [(crate::i18n::tr("拖入"), crate::i18n::tr("把图片或文件夹拖进窗口")), (crate::i18n::tr("双击"), crate::i18n::tr("在资源管理器里用 SwiftView 打开图片")), ("Esc", crate::i18n::tr("退出"))];
        for (i, (k, d)) in hints.iter().enumerate() {
            let y = c.y + 24.0 + i as f32 * 30.0;
            keycap(&painter, pos2(c.x - 70.0, y), k);
            painter.text(pos2(c.x - 40.0, y), Align2::LEFT_CENTER, *d, font(13.0), t::text2());
        }
    }

    // ── 错误卡片 ──
    if let Some((name, msg)) = &o.error {
        let w = 420.0f32.min(screen.width() - 40.0);
        let title = painter.layout(crate::tf!("无法显示 {0}", name), font(14.0), t::text(), w - 40.0);
        let body = painter.layout(msg.clone(), font(12.5), t::text2(), w - 40.0);
        let h = title.size().y + body.size().y + 52.0;
        let rect = Rect::from_center_size(screen.center(), vec2(w, h));
        painter.rect(rect, t::r_md(), t::glass_strong(), t::hairline(), egui::StrokeKind::Inside);
        painter.rect_filled(Rect::from_min_size(rect.min + vec2(20.0, 22.0), vec2(3.0, title.size().y)), 2.0, t::warn());
        let tp = rect.min + vec2(32.0, 22.0);
        let th = title.size().y;
        painter.galley(tp, title, t::text());
        painter.galley(tp + vec2(-12.0, th + 10.0), body, t::text2());
    }

    // ── Toast：底部居中胶囊，带强调色小圆点 ──
    if let Some(toast) = o.toast {
        let a = toast.alpha(now);
        if a > 0.0 {
            let galley = painter.layout_no_wrap(toast.text.clone(), font(13.0), t::with_alpha(t::text(), a));
            let pad = vec2(16.0, 9.0);
            let dot = 14.0;
            let size = galley.size() + pad * 2.0 + vec2(dot, 0.0);
            let lift = (1.0 - a) * 8.0;
            let bottom_gap = if o.hud.is_some() { 64.0 } else { 28.0 };
            let pos = Pos2::new(screen.center().x - size.x / 2.0, screen.bottom() - bottom_gap - size.y + lift);
            let rect = Rect::from_min_size(pos, size);
            painter.rect(rect, t::R_PILL, t::with_alpha(t::glass_strong(), a), Stroke::new(1.0, t::with_alpha(t::hairline_color(), a)), egui::StrokeKind::Inside);
            painter.circle_filled(pos2(rect.left() + pad.x + 3.0, rect.center().y), 3.0, t::with_alpha(t::accent(), a));
            painter.galley(pos + pad + vec2(dot, 0.0), galley, t::text());
            if a < 1.0 {
                animating = true;
            }
        }
    }

    if animating {
        ctx.request_repaint();
    }
    let _ = Shape::Noop;
}

fn keycap(p: &egui::Painter, center: Pos2, label: &str) {
    let g = p.layout_no_wrap(label.to_string(), font(11.5), t::text2());
    let size = vec2(g.size().x.max(14.0) + 14.0, 22.0);
    let rect = Rect::from_center_size(center, size);
    p.rect(rect, t::r_sm(), t::fill_hover(), t::hairline(), egui::StrokeKind::Inside);
    p.galley(rect.center() - g.size() / 2.0, g, t::text2());
}
