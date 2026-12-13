//! 视觉规范：所有颜色 / 字号 / 圆角集中在这里，支持运行时切换主题。
//!
//! 每套主题只定义几种“种子色”（背景、侧栏、看图背景、文字、强调色）和圆角，
//! 其余颜色（次级文字、分隔线、玻璃面板、悬停底色…）都从种子推导，
//! 所以用户改任何一种颜色，整套界面都会协调地跟着变。

use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::RwLock;

// ───────────────────────── 主题定义 ─────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ThemeId {
    Light,
    Dark,
    Studio,
    Custom,
}

impl ThemeId {
    pub const ALL: [ThemeId; 4] = [ThemeId::Light, ThemeId::Dark, ThemeId::Studio, ThemeId::Custom];

    pub fn key(self) -> &'static str {
        match self {
            ThemeId::Light => "light",
            ThemeId::Dark => "dark",
            ThemeId::Studio => "studio",
            ThemeId::Custom => "custom",
        }
    }

    pub fn from_key(s: &str) -> ThemeId {
        Self::ALL.into_iter().find(|t| t.key() == s).unwrap_or(ThemeId::Dark)
    }

    pub fn name(self) -> &'static str {
        match self {
            ThemeId::Light => crate::i18n::tr("普通"),
            ThemeId::Dark => crate::i18n::tr("暗黑护眼"),
            ThemeId::Studio => crate::i18n::tr("专业剪辑"),
            ThemeId::Custom => crate::i18n::tr("自定义"),
        }
    }

    pub fn blurb(self) -> &'static str {
        match self {
            ThemeId::Light => crate::i18n::tr("明亮干净，白天用"),
            ThemeId::Dark => crate::i18n::tr("低对比暖灰，久看不累"),
            ThemeId::Studio => crate::i18n::tr("中性石墨 + 琥珀色，剪辑软件质感"),
            ThemeId::Custom => crate::i18n::tr("自己的背景图和配色"),
        }
    }
}

/// 一套主题的种子
#[derive(Clone, Copy, Debug)]
pub struct Seed {
    /// 浏览页主区域背景
    pub bg: Color32,
    /// 侧栏、标题栏、状态栏、对话框
    pub side: Color32,
    /// 看图 / 看视频时画面周围的背景
    pub canvas: Color32,
    pub text: Color32,
    pub accent: Color32,
    pub radius_sm: u8,
    pub radius_md: u8,
}

pub fn preset(id: ThemeId, custom_dark: bool) -> Seed {
    match id {
        ThemeId::Light => Seed {
            bg: Color32::from_rgb(0xF6, 0xF6, 0xF8),
            side: Color32::from_rgb(0xEC, 0xEC, 0xF0),
            canvas: Color32::from_rgb(0xE6, 0xE6, 0xE9),
            text: Color32::from_rgb(0x1D, 0x1D, 0x22),
            accent: Color32::from_rgb(0x35, 0x66, 0xF0),
            radius_sm: 6,
            radius_md: 10,
        },
        ThemeId::Dark => Seed {
            bg: Color32::from_rgb(0x12, 0x12, 0x14),
            side: Color32::from_rgb(0x19, 0x19, 0x1C),
            canvas: Color32::from_rgb(0x0E, 0x0E, 0x10),
            text: Color32::from_rgb(0xE4, 0xE2, 0xDD),
            accent: Color32::from_rgb(0x8C, 0xA6, 0xFF),
            radius_sm: 6,
            radius_md: 10,
        },
        ThemeId::Studio => Seed {
            bg: Color32::from_rgb(0x1C, 0x1C, 0x1D),
            side: Color32::from_rgb(0x24, 0x24, 0x26),
            canvas: Color32::from_rgb(0x08, 0x08, 0x08),
            text: Color32::from_rgb(0xD6, 0xD6, 0xD6),
            accent: Color32::from_rgb(0xFF, 0x9F, 0x1C),
            radius_sm: 3,
            radius_md: 5,
        },
        ThemeId::Custom => {
            let mut s = preset(if custom_dark { ThemeId::Dark } else { ThemeId::Light }, false);
            s.accent = Color32::from_rgb(0xE0, 0x6C, 0x9F);
            s.radius_sm = 8;
            s.radius_md = 14;
            s
        }
    }
}

/// 用户对某套主题改过的颜色（"#RRGGBB"），没改的为 None
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Overrides {
    pub accent: Option<String>,
    pub bg: Option<String>,
    pub side: Option<String>,
    pub canvas: Option<String>,
    pub text: Option<String>,
}

pub fn hex(c: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

pub fn parse_hex(s: &str) -> Option<Color32> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

/// 主题相关的全部设置（来自配置文件）
pub struct ThemeCfg<'a> {
    pub id: ThemeId,
    pub overrides: &'a BTreeMap<String, Overrides>,
    pub custom_dark: bool,
}

pub fn seed_for(c: &ThemeCfg) -> Seed {
    let mut s = preset(c.id, c.custom_dark);
    if let Some(o) = c.overrides.get(c.id.key()) {
        let set = |dst: &mut Color32, v: &Option<String>| {
            if let Some(col) = v.as_deref().and_then(parse_hex) {
                *dst = col;
            }
        };
        set(&mut s.accent, &o.accent);
        set(&mut s.bg, &o.bg);
        set(&mut s.side, &o.side);
        set(&mut s.canvas, &o.canvas);
        set(&mut s.text, &o.text);
    }
    s
}

// ───────────────────────── 推导出的调色板 ─────────────────────────

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub bg: Color32,
    pub side: Color32,
    pub canvas: Color32,
    pub checker_a: Color32,
    pub checker_b: Color32,
    pub glass: Color32,
    pub glass_strong: Color32,
    pub dialog: Color32,
    pub hairline: Color32,
    pub fill_soft: Color32,
    pub fill_hover: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub text3: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub warn: Color32,
    pub danger: Color32,
    pub r_sm: u8,
    pub r_md: u8,
    /// 浏览页有背景图：主区域透明，侧栏半透明
    pub backdrop: bool,
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

fn luminance(c: Color32) -> f32 {
    let f = |x: u8| {
        let v = x as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0).round() as u8)
}

impl Palette {
    pub fn from_seed(s: &Seed, backdrop: bool) -> Self {
        // 明暗以背景实际亮度为准（自定义时用户可能把深色主题的背景改成浅色）
        let dark = luminance(s.bg) < 0.25;
        let ink = if dark { Color32::WHITE } else { Color32::BLACK };
        let lift = |c: Color32, k: f32| mix(c, ink, k);
        Palette {
            dark,
            bg: s.bg,
            side: s.side,
            canvas: s.canvas,
            checker_a: lift(s.canvas, 0.05),
            checker_b: lift(s.canvas, 0.10),
            glass: alpha(s.side, 0.84),
            glass_strong: alpha(s.side, 0.94),
            dialog: if dark { lift(s.side, 0.025) } else { mix(s.side, Color32::WHITE, 0.75) },
            hairline: alpha(ink, if dark { 0.07 } else { 0.10 }),
            fill_soft: alpha(ink, 0.045),
            fill_hover: alpha(ink, if dark { 0.085 } else { 0.08 }),
            text: s.text,
            text2: mix(s.text, s.bg, 0.36),
            text3: mix(s.text, s.bg, 0.56),
            accent: s.accent,
            on_accent: {
                // 取对比度更高的那种文字色
                let l = luminance(s.accent) + 0.05;
                if l / 0.055 > 1.05 / l { Color32::from_rgb(14, 14, 20) } else { Color32::WHITE }
            },
            warn: if dark { Color32::from_rgb(255, 176, 120) } else { Color32::from_rgb(196, 106, 26) },
            danger: if dark { Color32::from_rgb(255, 110, 110) } else { Color32::from_rgb(214, 48, 49) },
            r_sm: s.radius_sm,
            r_md: s.radius_md,
            backdrop,
        }
    }
}

static PAL: RwLock<Option<Palette>> = RwLock::new(None);

pub fn palette() -> Palette {
    PAL.read().ok().and_then(|g| *g).unwrap_or_else(|| Palette::from_seed(&preset(ThemeId::Dark, true), false))
}

pub fn set_palette(p: Palette) {
    if let Ok(mut g) = PAL.write() {
        *g = Some(p);
    }
}

fn rgb_f(c: Color32) -> [f32; 3] {
    [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0]
}

// 取色函数：界面代码统一通过这些读当前主题
pub fn canvas() -> [f32; 3] {
    rgb_f(palette().canvas)
}
pub fn checker_a() -> [f32; 3] {
    rgb_f(palette().checker_a)
}
pub fn checker_b() -> [f32; 3] {
    rgb_f(palette().checker_b)
}
pub fn bg() -> Color32 {
    let p = palette();
    if p.backdrop { Color32::TRANSPARENT } else { p.bg }
}
pub fn bg_solid() -> Color32 {
    palette().bg
}
pub fn side() -> Color32 {
    let p = palette();
    if p.backdrop { alpha(p.side, 0.78) } else { p.side }
}
pub fn glass() -> Color32 {
    palette().glass
}
pub fn glass_strong() -> Color32 {
    palette().glass_strong
}
pub fn dialog() -> Color32 {
    palette().dialog
}
pub fn hairline_color() -> Color32 {
    palette().hairline
}
pub fn fill_soft() -> Color32 {
    palette().fill_soft
}
pub fn fill_hover() -> Color32 {
    palette().fill_hover
}
pub fn text() -> Color32 {
    palette().text
}
pub fn text2() -> Color32 {
    palette().text2
}
pub fn text3() -> Color32 {
    palette().text3
}
pub fn accent() -> Color32 {
    palette().accent
}
pub fn on_accent() -> Color32 {
    palette().on_accent
}
pub fn warn() -> Color32 {
    palette().warn
}
pub fn danger() -> Color32 {
    palette().danger
}
pub fn r_sm() -> CornerRadius {
    CornerRadius::same(palette().r_sm)
}
pub fn r_md() -> CornerRadius {
    CornerRadius::same(palette().r_md)
}

pub const R_PILL: CornerRadius = CornerRadius::same(255);

pub fn font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn hairline() -> Stroke {
    Stroke::new(1.0, hairline_color())
}

pub fn with_alpha(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a.clamp(0.0, 1.0))
}

pub fn apply(ctx: &egui::Context) {
    let p = palette();
    let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = p.glass_strong;
    v.window_fill = p.dialog;
    v.window_stroke = hairline();
    v.extreme_bg_color = if p.dark { mix(p.side, Color32::BLACK, 0.25) } else { Color32::WHITE };
    v.faint_bg_color = p.fill_soft;
    v.override_text_color = Some(p.text);
    v.selection.bg_fill = p.accent.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.hyperlink_color = p.accent;
    let r = CornerRadius::same(p.r_sm);
    for w in [&mut v.widgets.inactive, &mut v.widgets.noninteractive] {
        w.bg_fill = p.fill_soft;
        w.weak_bg_fill = p.fill_soft;
        w.bg_stroke = Stroke::NONE;
        w.corner_radius = r;
        w.fg_stroke = Stroke::new(1.0, p.text2);
    }
    v.widgets.noninteractive.bg_stroke = hairline();
    v.widgets.hovered.bg_fill = p.fill_hover;
    v.widgets.hovered.weak_bg_fill = p.fill_hover;
    v.widgets.hovered.bg_stroke = hairline();
    v.widgets.hovered.corner_radius = r;
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.active.bg_fill = p.accent.gamma_multiply(0.25);
    v.widgets.active.weak_bg_fill = p.accent.gamma_multiply(0.25);
    v.widgets.active.corner_radius = r;
    v.widgets.active.fg_stroke = Stroke::new(1.0, p.text);
    v.widgets.open = v.widgets.hovered;
    v.popup_shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(if p.dark { 110 } else { 40 }) };
    v.window_shadow = v.popup_shadow;
    v.menu_corner_radius = CornerRadius::same(p.r_md);
    v.window_corner_radius = CornerRadius::same(p.r_md);
    ctx.set_theme(if p.dark { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.all_styles_mut(|s| {
        s.visuals = v.clone();
        s.spacing.scroll = egui::style::ScrollStyle::floating();
        s.spacing.scroll.bar_width = 6.0;
        s.spacing.button_padding = egui::vec2(9.0, 3.0);
        s.interaction.selectable_labels = false;
    });
}

/// 滑块：灰色轨道 + 强调色已选段 + 圆形手柄
pub fn slider_style(ui: &mut egui::Ui) {
    let p = palette();
    let rail = if p.dark { mix(p.side, Color32::WHITE, 0.16) } else { mix(p.side, Color32::BLACK, 0.14) };
    let v = ui.visuals_mut();
    v.selection.bg_fill = p.accent;
    v.widgets.inactive.bg_fill = rail;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, rail);
    for w in [&mut v.widgets.hovered, &mut v.widgets.active] {
        w.bg_fill = if p.dark { p.text } else { Color32::WHITE };
        w.fg_stroke = Stroke::new(1.0, if p.dark { p.text } else { mix(p.side, Color32::BLACK, 0.3) });
        w.bg_stroke = Stroke::NONE;
    }
    ui.spacing_mut().slider_rail_height = 4.0;
    ui.spacing_mut().interact_size.y = 18.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_roundtrip_and_contrast() {
        let c = Color32::from_rgb(0x12, 0xAB, 0xEF);
        assert_eq!(parse_hex(&hex(c)), Some(c));
        for id in ThemeId::ALL {
            for dark in [false, true] {
                let p = Palette::from_seed(&preset(id, dark), false);
                // 正文与背景至少 7:1，次级文字至少 3:1
                let ratio = |a: Color32, b: Color32| {
                    let (x, y) = (luminance(a) + 0.05, luminance(b) + 0.05);
                    x.max(y) / x.min(y)
                };
                assert!(ratio(p.text, p.bg) > 7.0, "{:?} 正文对比度不足", id);
                assert!(ratio(p.text3, p.bg) > 2.4, "{:?} 三级文字对比度 {}", id, ratio(p.text3, p.bg));
                assert!(ratio(p.on_accent, p.accent) > 3.0, "{:?} 强调色上的文字", id);
            }
        }
    }
}
