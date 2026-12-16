//! 矢量小图标：全部用线段 / 圆角矩形绘制，任何 DPI 下都清晰，且不依赖字体里有没有这个符号。

use crate::theme as t;
use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Back,
    Forward,
    Up,
    Refresh,
    List,
    Gear,
    Close,
    Max,
    Restore,
    Min,
    Search,
    Star,
    Drive,
    Desktop,
    Picture,
    Download,
    Plus,
    SortAsc,
    SortDesc,
    Grid,
    Chevron,
    ChevronDown,
    Folder,
    Film,
    Clock,
}

pub fn paint(p: &Painter, r: Rect, icon: Icon, color: Color32) {
    let c = r.center();
    let s = r.width().min(r.height());
    let k = s / 16.0; // 设计网格 16×16
    let st = Stroke::new((1.35 * k).max(1.0), color);
    let at = |x: f32, y: f32| pos2(c.x + (x - 8.0) * k, c.y + (y - 8.0) * k);
    let line = |pts: &[(f32, f32)]| {
        p.add(Shape::line(pts.iter().map(|&(x, y)| at(x, y)).collect(), st));
    };
    match icon {
        Icon::Back => {
            line(&[(9.5, 3.5), (5.0, 8.0), (9.5, 12.5)]);
        }
        Icon::Forward => {
            line(&[(6.5, 3.5), (11.0, 8.0), (6.5, 12.5)]);
        }
        Icon::Refresh => {
            // 大半个圆弧 + 右上箭头
            let pts: Vec<Pos2> = (0..=20)
                .map(|i| {
                    let a = -0.35 + i as f32 / 20.0 * 5.2;
                    c + vec2(a.cos(), a.sin()) * 4.8 * k
                })
                .collect();
            p.add(Shape::line(pts, st));
            let tip = c + vec2((-0.35f32).cos(), (-0.35f32).sin()) * 4.8 * k;
            p.line_segment([tip, tip + vec2(0.2, -3.0) * k], st);
            p.line_segment([tip, tip + vec2(-3.0, -0.6) * k], st);
        }
        Icon::List => {
            for y in [4.5, 8.0, 11.5] {
                p.circle_filled(at(3.6, y), 0.95 * k, color);
                line(&[(6.2, y), (13.0, y)]);
            }
        }
        Icon::Up => {
            line(&[(3.5, 9.5), (8.0, 5.0), (12.5, 9.5)]);
        }
        Icon::Chevron => line(&[(6.5, 4.0), (10.5, 8.0), (6.5, 12.0)]),
        Icon::ChevronDown => line(&[(4.0, 6.5), (8.0, 10.5), (12.0, 6.5)]),
        Icon::Close => {
            line(&[(4.0, 4.0), (12.0, 12.0)]);
            line(&[(12.0, 4.0), (4.0, 12.0)]);
        }
        Icon::Min => line(&[(3.5, 8.0), (12.5, 8.0)]),
        Icon::Max => {
            p.rect_stroke(Rect::from_min_max(at(3.5, 3.5), at(12.5, 12.5)), CornerRadius::same((1.5 * k) as u8), st, egui::StrokeKind::Middle);
        }
        Icon::Restore => {
            p.rect_stroke(Rect::from_min_max(at(3.5, 5.5), at(10.5, 12.5)), CornerRadius::same((1.2 * k) as u8), st, egui::StrokeKind::Middle);
            line(&[(5.5, 3.5), (12.5, 3.5), (12.5, 10.5)]);
        }
        Icon::Search => {
            p.circle_stroke(at(7.0, 7.0), 4.0 * k, st);
            line(&[(10.0, 10.0), (13.0, 13.0)]);
        }
        Icon::Plus => {
            line(&[(8.0, 3.5), (8.0, 12.5)]);
            line(&[(3.5, 8.0), (12.5, 8.0)]);
        }
        Icon::Gear => {
            p.circle_stroke(c, 2.2 * k, st);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([c + d * 4.6 * k, c + d * 6.4 * k], Stroke::new(st.width * 1.6, color));
            }
            p.circle_stroke(c, 4.6 * k, st);
        }
        Icon::Star => {
            let pts: Vec<Pos2> = (0..10)
                .map(|i| {
                    let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
                    let rr = if i % 2 == 0 { 5.6 } else { 2.5 } * k;
                    c + vec2(a.cos(), a.sin()) * rr + vec2(0.0, 0.6 * k)
                })
                .collect();
            p.add(Shape::closed_line(pts, st));
        }
        Icon::Drive => {
            p.rect_stroke(Rect::from_min_max(at(2.5, 5.0), at(13.5, 11.5)), CornerRadius::same((1.6 * k) as u8), st, egui::StrokeKind::Middle);
            p.circle_filled(at(11.0, 8.25), 0.9 * k, color);
        }
        Icon::Desktop => {
            p.rect_stroke(Rect::from_min_max(at(2.5, 3.5), at(13.5, 10.5)), CornerRadius::same((1.4 * k) as u8), st, egui::StrokeKind::Middle);
            line(&[(6.0, 13.0), (10.0, 13.0)]);
            line(&[(8.0, 10.5), (8.0, 13.0)]);
        }
        Icon::Picture => {
            p.rect_stroke(Rect::from_min_max(at(2.5, 3.5), at(13.5, 12.5)), CornerRadius::same((1.6 * k) as u8), st, egui::StrokeKind::Middle);
            line(&[(3.0, 11.5), (6.5, 8.0), (9.0, 10.5), (10.5, 9.0), (13.0, 11.5)]);
            p.circle_filled(at(10.5, 6.2), 1.0 * k, color);
        }
        Icon::Download => {
            line(&[(8.0, 2.5), (8.0, 10.0)]);
            line(&[(4.8, 7.0), (8.0, 10.2), (11.2, 7.0)]);
            line(&[(3.0, 13.0), (13.0, 13.0)]);
        }
        Icon::SortDesc | Icon::SortAsc => {
            let (a, b) = if icon == Icon::SortDesc { (3.0, 13.0) } else { (13.0, 3.0) };
            line(&[(5.0, a), (5.0, b)]);
            let tip = b;
            let dir = if icon == Icon::SortDesc { -1.0 } else { 1.0 };
            line(&[(2.8, tip + dir * 2.4), (5.0, tip), (7.2, tip + dir * 2.4)]);
            line(&[(9.5, 4.5), (13.5, 4.5)]);
            line(&[(9.5, 8.0), (12.5, 8.0)]);
            line(&[(9.5, 11.5), (11.5, 11.5)]);
        }
        Icon::Folder => {
            p.add(Shape::line(
                [(2.5, 4.0), (6.3, 4.0), (7.8, 5.6), (13.5, 5.6), (13.5, 12.5), (2.5, 12.5), (2.5, 4.0)].iter().map(|&(x, y)| at(x, y)).collect(),
                st,
            ));
        }
        Icon::Film => {
            p.rect_stroke(Rect::from_min_max(at(2.5, 3.5), at(13.5, 12.5)), CornerRadius::same((1.6 * k) as u8), st, egui::StrokeKind::Middle);
            p.add(Shape::convex_polygon(vec![at(6.6, 5.6), at(10.8, 8.0), at(6.6, 10.4)], color, Stroke::NONE));
        }
        Icon::Clock => {
            p.circle_stroke(at(8.0, 8.0), 5.6 * k, st);
            line(&[(8.0, 4.8), (8.0, 8.0), (10.3, 9.4)]);
        }
        Icon::Grid => {
            for (x, y) in [(3.0, 3.0), (8.8, 3.0), (3.0, 8.8), (8.8, 8.8)] {
                p.rect_stroke(Rect::from_min_size(at(x, y), Vec2::splat(4.2 * k)), CornerRadius::same((1.0 * k) as u8), st, egui::StrokeKind::Middle);
            }
        }
    }
}

/// 文件夹图标（两层圆角板，带强调色）
pub fn folder(p: &Painter, r: Rect, alpha: f32) {
    let w = r.width().min(r.height() * 1.25);
    let h = w * 0.78;
    let body = Rect::from_center_size(r.center() + vec2(0.0, h * 0.04), vec2(w, h));
    let rad = CornerRadius::same((w * 0.07).clamp(2.0, 12.0) as u8);
    // 文件夹图标跟随强调色：后片偏暗，前片略提亮（浅色主题更柔和）
    let a = t::accent();
    let m = |c: Color32, k: f32| Color32::from_rgb((a.r() as f32 + (c.r() as f32 - a.r() as f32) * k) as u8, (a.g() as f32 + (c.g() as f32 - a.g() as f32) * k) as u8, (a.b() as f32 + (c.b() as f32 - a.b() as f32) * k) as u8);
    let light = t::bg_solid().r() > 128;
    let back = m(Color32::BLACK, if light { 0.12 } else { 0.34 });
    let front = if light { m(Color32::WHITE, 0.28) } else { m(Color32::BLACK, 0.1) };
    let tab = Rect::from_min_size(body.min, vec2(w * 0.42, h * 0.22));
    p.rect_filled(tab, rad, t::with_alpha(back, alpha));
    p.rect_filled(Rect::from_min_max(pos2(body.min.x, body.min.y + h * 0.12), body.max), rad, t::with_alpha(back, alpha));
    p.rect_filled(Rect::from_min_max(pos2(body.min.x, body.min.y + h * 0.28), body.max), rad, t::with_alpha(front, alpha));
}

/// 无边框图标按钮：悬停浅色底；`danger` 悬停红底（关闭按钮）
pub fn button(ui: &mut Ui, icon: Icon, size: Vec2, tooltip: &str, danger: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    if hovered {
        let fill = if danger { Color32::from_rgb(196, 43, 28) } else { t::fill_hover() };
        let rad = if danger { CornerRadius::ZERO } else { t::r_sm() };
        ui.painter().rect_filled(rect, rad, fill);
    }
    let color = if hovered { t::text() } else { t::text2() };
    paint(ui.painter(), Rect::from_center_size(rect.center(), Vec2::splat(16.0)), icon, color);
    if tooltip.is_empty() { resp } else { resp.on_hover_text(tooltip) }
}

/// 精选旗标的颜色（各主题通用的琥珀色，深浅背景上都醒目）
pub const PICK: Color32 = Color32::from_rgb(255, 184, 48);

/// 精选小旗：深色圆底 + 琥珀色旗子（在任何缩略图上都看得清）
pub fn flag_badge(p: &Painter, c: Pos2, r: f32) {
    p.circle(c, r, Color32::from_rgba_unmultiplied(12, 12, 14, 175), Stroke::new(1.0, Color32::from_white_alpha(40)));
    flag(p, c, r * 1.15, PICK);
}

/// 旗子本体（以 c 为中心，s 为高度）
pub fn flag(p: &Painter, c: Pos2, s: f32, color: Color32) {
    let k = s / 16.0;
    let at = |x: f32, y: f32| pos2(c.x + (x - 8.0) * k, c.y + (y - 8.0) * k);
    p.line_segment([at(4.6, 2.6), at(4.6, 13.6)], Stroke::new((1.5 * k).max(1.0), color));
    p.add(Shape::convex_polygon(vec![at(5.2, 2.8), at(12.6, 5.4), at(5.2, 8.6)], color, Stroke::NONE));
}

/// 多选勾：强调色圆 + 白勾
pub fn check_badge(p: &Painter, c: Pos2, r: f32, on: bool) {
    if on {
        p.circle(c, r, t::accent(), Stroke::new(1.5, Color32::from_white_alpha(230)));
        let k = r / 8.0;
        p.add(Shape::line(vec![c + vec2(-3.6, 0.2) * k, c + vec2(-1.0, 2.8) * k, c + vec2(3.8, -2.6) * k], Stroke::new(1.6 * k.max(0.8), t::on_accent())));
    } else {
        p.circle(c, r, Color32::from_rgba_unmultiplied(12, 12, 14, 110), Stroke::new(1.5, Color32::from_white_alpha(200)));
    }
}
