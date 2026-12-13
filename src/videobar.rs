//! 视频控制条：底部居中的玻璃胶囊。
//! [播放/暂停]  0:12  ━━━━━●──────  4:56  [1.5×] [循环] [音量 ━━]
//! 进度条悬停显示时间气泡，拖动即时跳转；鼠标静止 2 秒后淡出（暂停时常驻）。

use crate::theme::{self as t, font};
use crate::video::{Status, format_time};
use egui::{Align2, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, pos2, vec2};

/// 时间轴标记颜色
pub const MARK: Color32 = Color32::from_rgb(0xFF, 0xC8, 0x57);

/// 入出点区间颜色
pub const CLIP: Color32 = Color32::from_rgb(0x5E, 0xE0, 0xB5);

pub const BAR_H: f32 = 48.0;
pub const BAR_GAP: f32 = 14.0;

#[derive(Default)]
pub struct BarOut {
    pub toggle: bool,
    /// (秒, 快速)：拖动中快速跳关键帧，松手 / 单击精确跳转
    pub seek: Option<(f64, bool)>,
    pub volume: Option<f64>,
    pub mute: Option<bool>,
    pub loop_toggle: bool,
    pub rate_reset: bool,
    /// 鼠标在控制条上 / 正在拖动：保持显示
    pub engaged: bool,
    /// 鼠标悬停在进度条上对应的时间（用于预览小画面）
    pub hover_time: Option<f64>,
}

pub fn show(ctx: &egui::Context, st: &Status, alpha: f32, right_inset: f32, preview: Option<&egui::TextureHandle>, marks: &[f64], clip: (Option<f64>, Option<f64>)) -> BarOut {
    let mut out = BarOut::default();
    if alpha <= 0.0 {
        return out;
    }
    let full = ctx.content_rect();
    let screen = Rect::from_min_max(full.min, pos2(full.max.x - right_inset, full.max.y));
    let w = (screen.width() - 32.0).clamp(280.0, 760.0);
    let rect = Rect::from_min_size(pos2(screen.center().x - w / 2.0, screen.bottom() - BAR_GAP - BAR_H), vec2(w, BAR_H));
    let a = |c: Color32| t::with_alpha(c, alpha);

    egui::Area::new(egui::Id::unique("video-bar"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .interactable(alpha > 0.3)
        .show(ctx, |ui| {
            let (_, bg) = ui.allocate_exact_size(rect.size(), Sense::hover());
            out.engaged |= bg.hovered();
            let p = ui.painter().clone();
            p.rect(rect, t::R_PILL, a(t::glass_strong()), Stroke::new(1.0, a(t::hairline_color())), StrokeKind::Inside);
            let cy = rect.center().y;
            let mut x = rect.left() + 8.0;

            // ── 播放 / 暂停 ──
            let br = Rect::from_center_size(pos2(x + 16.0, cy), vec2(32.0, 32.0));
            let r = ui.interact(br, ui.scope_id().with("play"), Sense::click());
            let playing = !st.paused && !st.ended;
            if r.hovered() {
                p.circle_filled(br.center(), 16.0, a(t::fill_hover()));
            }
            if playing {
                for dx in [-4.0, 4.0] {
                    p.rect_filled(Rect::from_center_size(br.center() + vec2(dx, 0.0), vec2(3.5, 13.0)), 1.5, a(t::text()));
                }
            } else {
                let c = br.center() + vec2(1.5, 0.0);
                p.add(egui::Shape::convex_polygon(
                    vec![c + vec2(-5.0, -7.5), c + vec2(8.0, 0.0), c + vec2(-5.0, 7.5)],
                    a(t::text()),
                    Stroke::NONE,
                ));
            }
            out.toggle |= r.clicked();
            out.engaged |= r.hovered();
            x += 40.0;

            // ── 右侧：速度、循环、音量 ──
            let mut rx = rect.right() - 16.0;
            let vol_w = 72.0;
            let vol = Rect::from_min_max(pos2(rx - vol_w, cy - 10.0), pos2(rx, cy + 10.0));
            rx -= vol_w + 6.0;
            let vr = ui.interact(vol, ui.scope_id().with("vol"), Sense::click_and_drag());
            let v = if st.muted { 0.0 } else { st.volume as f32 };
            let track = Rect::from_center_size(vol.center(), vec2(vol.width(), 3.0));
            p.rect_filled(track, CornerRadius::same(2), a(t::fill_hover()));
            p.rect_filled(Rect::from_min_size(track.min, vec2(track.width() * v, 3.0)), CornerRadius::same(2), a(t::text2()));
            if vr.hovered() || vr.dragged() {
                p.circle_filled(pos2(track.left() + track.width() * v, cy), 5.0, a(t::text()));
            }
            if (vr.dragged() || vr.clicked())
                && let Some(pp) = vr.interact_pointer_pos()
            {
                out.volume = Some(((pp.x - track.left()) / track.width()).clamp(0.0, 1.0) as f64);
            }
            out.engaged |= vr.hovered() || vr.dragged();

            let sr = Rect::from_center_size(pos2(rx - 14.0, cy), vec2(28.0, 28.0));
            rx -= 30.0;
            let r = ui.interact(sr, ui.scope_id().with("mute"), Sense::click());
            if r.hovered() {
                p.circle_filled(sr.center(), 14.0, a(t::fill_hover()));
            }
            speaker(&p, sr.center(), if st.muted || st.volume <= 0.001 { 0 } else if st.volume < 0.5 { 1 } else { 2 }, a(t::text2()));
            out.mute = r.clicked().then_some(!st.muted);
            out.engaged |= r.hovered();
            if !st.has_audio && st.loaded {
                // 无音轨：音量区淡显
                p.rect_filled(vol.union(sr).expand(2.0), 0.0, a(t::with_alpha(t::glass_strong(), 0.6)));
            }

            let lr = Rect::from_center_size(pos2(rx - 14.0, cy), vec2(28.0, 28.0));
            rx -= 30.0;
            let r = ui.interact(lr, ui.scope_id().with("loop"), Sense::click());
            if r.hovered() {
                p.circle_filled(lr.center(), 14.0, a(t::fill_hover()));
            }
            loop_icon(&p, lr.center(), if st.looping { a(t::accent()) } else { a(t::text3()) });
            out.loop_toggle = r.clicked();
            out.engaged |= r.hovered();
            r.on_hover_text(if st.looping { crate::i18n::tr("循环播放：开 (L)") } else { crate::i18n::tr("循环播放：关 (L)") });

            if (st.rate - 1.0).abs() > 0.01 {
                let g = p.layout_no_wrap(format!("{:.2}×", st.rate).replace(".00×", "×").replace("0×", "×"), font(11.5), a(t::accent()));
                let pr = Rect::from_center_size(pos2(rx - g.size().x / 2.0 - 10.0, cy), g.size() + vec2(14.0, 6.0));
                rx -= pr.width() + 6.0;
                let r = ui.interact(pr, ui.scope_id().with("rate"), Sense::click());
                p.rect(pr, t::R_PILL, a(if r.hovered() { t::fill_hover() } else { t::fill_soft() }), Stroke::NONE, StrokeKind::Inside);
                p.galley(pr.center() - g.size() / 2.0, g, t::accent());
                out.rate_reset = r.clicked();
                out.engaged |= r.hovered();
                r.on_hover_text(crate::i18n::tr("恢复原速 (Z)"));
            }

            // ── 时间 + 进度条 ──
            let f = font(12.0);
            let cur = p.layout_no_wrap(format_time(st.position), f.clone(), a(t::text()));
            let dur = p.layout_no_wrap(format_time(st.duration), f, a(t::text3()));
            p.galley(pos2(x, cy - cur.size().y / 2.0), cur.clone(), t::text());
            x += cur.size().x.max(30.0) + 12.0;
            let dur_x = rx - 8.0 - dur.size().x;
            p.galley(pos2(dur_x, cy - dur.size().y / 2.0), dur, t::text3());
            let bar = Rect::from_min_max(pos2(x, cy - 12.0), pos2(dur_x - 12.0, cy + 12.0));
            if bar.width() > 20.0 {
                let r = ui.interact(bar, ui.scope_id().with("seek"), Sense::click_and_drag());
                let active = r.hovered() || r.dragged();
                let th = if active { 5.0 } else { 3.0 };
                let track = Rect::from_center_size(bar.center(), vec2(bar.width(), th));
                let frac = if st.duration > 0.0 { (st.position / st.duration).clamp(0.0, 1.0) as f32 } else { 0.0 };
                p.rect_filled(track, CornerRadius::same(3), a(t::fill_hover()));
                if st.duration > 0.0 && (clip.0.is_some() || clip.1.is_some()) {
                    // 入出点区间：比进度条略粗的半透明带，两端白色短竖线
                    let x_at = |v: f64| track.left() + track.width() * (v / st.duration).clamp(0.0, 1.0) as f32;
                    let (x0, x1) = (x_at(clip.0.unwrap_or(0.0)), x_at(clip.1.unwrap_or(st.duration)));
                    p.rect_filled(Rect::from_min_max(pos2(x0, cy - th / 2.0 - 3.0), pos2(x1, cy + th / 2.0 + 3.0)), CornerRadius::same(2), a(t::with_alpha(CLIP, 0.38)));
                    for (v, x) in [(clip.0, x0), (clip.1, x1)] {
                        if v.is_some() {
                            p.rect_filled(Rect::from_center_size(pos2(x, cy), vec2(2.0, th + 12.0)), CornerRadius::same(1), a(CLIP));
                        }
                    }
                }
                p.rect_filled(Rect::from_min_size(track.min, vec2(track.width() * frac, th)), CornerRadius::same(3), a(t::accent()));
                if st.duration > 0.0 {
                    // 时间轴标记：琥珀色小点，带深色描边，在进度色上也看得清
                    for m in marks {
                        let mx = track.left() + track.width() * (m / st.duration).clamp(0.0, 1.0) as f32;
                        p.circle(pos2(mx, cy), if active { 4.0 } else { 3.2 }, a(MARK), egui::Stroke::new(1.0, a(Color32::from_black_alpha(160))));
                    }
                }
                let pointer_t = r.interact_pointer_pos().or(r.hover_pos()).or(ctx.pointer_latest_pos()).map(|pp| ((pp.x - track.left()) / track.width()).clamp(0.0, 1.0));
                if active {
                    p.circle_filled(pos2(track.left() + track.width() * frac, cy), 6.5, a(Color32::WHITE));
                    if let Some(ft) = pointer_t
                        && st.duration > 0.0
                    {
                        let x = track.left() + track.width() * ft;
                        out.hover_time = Some(ft as f64 * st.duration);
                        let bp = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("video-bubble")));
                        let mut anchor = pos2(x, rect.top() - 8.0);
                        if let Some(tex) = preview {
                            anchor = preview_card(&bp, tex, x, rect.top() - 10.0, screen, alpha);
                        }
                        bubble(&bp, anchor, &format_time(ft as f64 * st.duration), alpha);
                    }
                }
                if let (Some(ft), true) = (pointer_t, st.duration > 0.0) {
                    let t = ft as f64 * st.duration;
                    if r.drag_stopped() || r.clicked() {
                        out.seek = Some((t, false));
                    } else if r.dragged() && r.drag_delta().x != 0.0 {
                        out.seek = Some((t, true));
                    }
                }
                out.engaged |= active;
            }
        });
    out
}

/// 进度条上方的时间气泡
fn bubble(p: &egui::Painter, anchor: Pos2, text: &str, alpha: f32) {
    let g = p.layout_no_wrap(text.to_string(), font(12.0), t::with_alpha(t::text(), alpha));
    let size = g.size() + vec2(16.0, 8.0);
    let r = Rect::from_min_size(pos2(anchor.x - size.x / 2.0, anchor.y - size.y), size);
    p.rect(r, t::r_sm(), t::with_alpha(t::glass_strong(), alpha), t::hairline(), StrokeKind::Inside);
    p.galley(r.center() - g.size() / 2.0, g, t::text());
}

/// 喇叭图标：level 0 = 静音（带 ×），1 = 一道声波，2 = 两道
fn speaker(p: &egui::Painter, c: Pos2, level: u8, col: Color32) {
    let body = vec![c + vec2(-7.0, -3.0), c + vec2(-4.0, -3.0), c + vec2(0.0, -7.0), c + vec2(0.0, 7.0), c + vec2(-4.0, 3.0), c + vec2(-7.0, 3.0)];
    p.add(egui::Shape::convex_polygon(body, col, Stroke::NONE));
    let s = Stroke::new(1.5, col);
    if level == 0 {
        p.line_segment([c + vec2(3.0, -3.0), c + vec2(8.0, 2.0)], s);
        p.line_segment([c + vec2(8.0, -3.0), c + vec2(3.0, 2.0)], s);
        return;
    }
    for i in 0..level {
        let rad = 4.0 + i as f32 * 3.5;
        let pts: Vec<Pos2> = (0..=8)
            .map(|k| {
                let ang = -0.8 + 1.6 * k as f32 / 8.0;
                c + vec2(1.0 + rad * ang.cos(), rad * ang.sin())
            })
            .collect();
        p.add(egui::Shape::line(pts, s));
    }
}

/// 循环图标：圆角矩形环 + 箭头
fn loop_icon(p: &egui::Painter, c: Pos2, col: Color32) {
    let s = Stroke::new(1.5, col);
    let r = Rect::from_center_size(c, vec2(15.0, 9.0));
    p.rect_stroke(r, CornerRadius::same(4), s, StrokeKind::Middle);
    // 右上角的箭头，遮住一段环线表示方向
    p.rect_filled(Rect::from_center_size(pos2(r.right() - 4.0, r.top()), vec2(3.0, 4.0)), 0.0, t::glass_strong());
    let tip = pos2(r.right() - 2.0, r.top());
    p.line_segment([tip, tip + vec2(-3.0, -3.0)], s);
    p.line_segment([tip, tip + vec2(-3.0, 3.0)], s);
    let _ = Align2::CENTER_CENTER;
}

/// 进度条上方的预览小画面，返回时间气泡的锚点
fn preview_card(p: &egui::Painter, tex: &egui::TextureHandle, x: f32, bottom: f32, screen: Rect, alpha: f32) -> Pos2 {
    let sz = tex.resolution_vec2();
    let w = 240.0f32.min(sz.x);
    let h = w * sz.y / sz.x.max(1.0);
    let left = (x - w / 2.0).clamp(screen.left() + 8.0, screen.right() - 8.0 - w);
    let r = Rect::from_min_size(pos2(left, bottom - h), vec2(w, h));
    p.rect_filled(r.expand(3.0), CornerRadius::same(8), t::with_alpha(t::glass_strong(), alpha));
    p.image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), t::with_alpha(Color32::WHITE, alpha));
    p.rect_stroke(r.expand(3.0), CornerRadius::same(8), t::hairline(), StrokeKind::Inside);
    // 时间气泡压在画面底部中间
    pos2(r.center().x, r.bottom() - 6.0)
}

/// 跳转加载中：画面中央的细圈转动
pub fn spinner(ctx: &egui::Context, right_inset: f32, bottom_inset: f32) {
    let full = ctx.content_rect();
    let c = pos2((full.left() + full.right() - right_inset) / 2.0, (full.top() + full.bottom() - bottom_inset) / 2.0);
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("video-spinner")));
    p.circle_filled(c, 26.0, t::with_alpha(t::glass_strong(), 0.85));
    let time = ctx.input(|i| i.time) as f32;
    let start = time * 5.0;
    let pts: Vec<Pos2> = (0..=24)
        .map(|k| {
            let a = start + k as f32 / 24.0 * 4.2;
            c + vec2(a.cos(), a.sin()) * 13.0
        })
        .collect();
    p.add(egui::Shape::line(pts, Stroke::new(2.5, t::accent())));
    ctx.request_repaint();
}

/// 控制条隐藏时右上角的倍速角标（非 1× 时）
pub fn rate_badge(ctx: &egui::Context, rate: f64, right_inset: f32, alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    let full = ctx.content_rect();
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("video-rate-badge")));
    let s = format!("{rate:.2}");
    let s = format!("{}×", s.trim_end_matches('0').trim_end_matches('.'));
    let g = p.layout_no_wrap(s, font(13.0), t::with_alpha(t::accent(), alpha));
    let r = Rect::from_min_size(pos2(full.right() - right_inset - g.size().x - 34.0, full.top() + 16.0), g.size() + vec2(18.0, 8.0));
    p.rect_filled(r, t::R_PILL, t::with_alpha(t::glass_strong(), alpha));
    p.galley(r.min + vec2(9.0, 4.0), g, t::accent());
}
