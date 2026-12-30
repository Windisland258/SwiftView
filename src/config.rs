//! 明文 TOML 配置。便携模式：exe 同目录存在 SwiftView.toml 时用它；
//! 否则放在 %APPDATA%\SwiftView\config.toml。浏览历史另存在 history.json（可在设置里关闭）。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// 主键盘 1~9 绑定的归类目录（空字符串 = 未设置）
    pub slots: [String; 9],
    /// X 键作为左手快捷删除
    pub delete_with_x: bool,
    /// 长按放大倍率：1.0 / 1.5 / 2.0
    pub hold_scale: f32,
    /// 滚轮：true = 缩放，false = 切图
    pub wheel_zoom: bool,
    /// ICC 色彩管理开关
    pub color_management: bool,
    /// 内存缓存上限（MB）
    pub cache_budget_mb: u64,
    /// 切图淡入淡出
    pub crossfade: bool,
    /// 浏览模式缩略图边长（逻辑像素）
    pub thumb_size: u32,
    /// 收藏夹（浏览模式左侧）
    pub favorites: Vec<String>,
    /// 看图模式按 Esc：true = 回到浏览模式，false = 退出程序
    pub esc_to_browser: bool,
    /// 窗口位置与大小（物理像素），None = 首次启动
    pub window: Option<WindowState>,
    /// 缩略图缓存上限（MB）
    pub thumb_cache_mb: u64,
    /// 缩略图缓存目录（空 = %LOCALAPPDATA%\SwiftView）
    pub cache_dir: String,
    /// 视频音量 0~1
    pub video_volume: f64,
    pub video_muted: bool,
    /// 视频播完自动从头循环
    pub video_loop: bool,
    /// 视频播完自动播放文件夹里的下一个视频
    pub video_autonext: bool,
    /// 用户改过的快捷键：动作 id → 键名列表（未列出的用默认）
    pub keys: std::collections::BTreeMap<String, Vec<String>>,
    /// 截图保存位置：0 = 视频旁的 _screenshots 子目录，1 = 视频同目录，2 = 指定目录
    pub shot_place: u8,
    pub shot_dir: String,
    /// 截图格式：false = PNG，true = JPG（质量 95）
    pub shot_jpg: bool,
    /// ffmpeg.exe 位置（空 = 自动在程序目录和 PATH 里找）
    pub ffmpeg_path: String,
    /// 界面语言：zh / ja / en（空 = 跟随系统）
    pub lang: String,
    /// 主题：light / dark / studio / custom
    pub theme: String,
    /// 各主题改过的颜色
    pub theme_colors: std::collections::BTreeMap<String, crate::theme::Overrides>,
    /// 自定义主题以深色为底
    pub custom_dark: bool,
    /// 自定义主题的背景图片
    pub backdrop: String,
    /// 背景图片上的暗化 / 提亮程度 0~0.9
    pub backdrop_dim: f32,
    /// 记录最近打开的文件夹 / 文件和视频播放位置（默认开，可关）
    pub history: bool,
    /// 适应窗口时小图 / 小视频最多放大几倍：1.0 = 不放大，0 = 不限
    pub upscale_max: f32,
    /// 看图时显示关闭按钮和左右翻页箭头（鼠标静止自动隐藏）
    pub nav_buttons: bool,
    /// 浏览模式用“详细信息”列表（false = 缩略图网格）
    pub list_view: bool,
    /// 双击打开图片时，窗口按图片大小和比例开（false = 沿用上次的窗口大小）
    pub fit_window: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct WindowState {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub maximized: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            slots: Default::default(),
            delete_with_x: true,
            hold_scale: 1.0,
            wheel_zoom: true,
            color_management: true,
            cache_budget_mb: 4096,
            crossfade: true,
            thumb_size: 160,
            favorites: Vec::new(),
            esc_to_browser: true,
            window: None,
            thumb_cache_mb: 1024,
            cache_dir: String::new(),
            video_volume: 0.8,
            video_muted: false,
            video_loop: false,
            video_autonext: false,
            keys: Default::default(),
            shot_place: 0,
            shot_dir: String::new(),
            shot_jpg: false,
            ffmpeg_path: String::new(),
            theme: "dark".into(),
            theme_colors: Default::default(),
            custom_dark: true,
            backdrop: String::new(),
            backdrop_dim: 0.45,
            history: true,
            lang: String::new(),
            upscale_max: 3.0,
            nav_buttons: true,
            list_view: false,
            fit_window: true,
        }
    }
}

pub fn path() -> PathBuf {
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
        let portable = dir.join("SwiftView.toml");
        if portable.exists() {
            return portable;
        }
    }
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    };
    base.unwrap_or_else(std::env::temp_dir).join("SwiftView").join("config.toml")
}

impl Config {
    pub fn load() -> Self {
        let p = path();
        match std::fs::read_to_string(&p) {
            Ok(s) => toml::from_str(&s).unwrap_or_else(|e| {
                log::warn!("配置解析失败 {}: {e}，使用默认值", p.display());
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) {
        let p = path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        match toml::to_string_pretty(self) {
            Ok(s) => {
                let s = crate::tf!("# SwiftView 配置（可直接编辑）\n# slots: 主键盘 1~9 对应的归类目录\n\n{0}", s);
                if let Err(e) = std::fs::write(&p, s) {
                    log::warn!("保存配置失败 {}: {e}", p.display());
                }
            }
            Err(e) => log::warn!("序列化配置失败: {e}"),
        }
    }

    pub fn slot(&self, i: usize) -> Option<PathBuf> {
        self.slots.get(i).filter(|s| !s.trim().is_empty()).map(PathBuf::from)
    }
}

impl Config {
    pub fn theme_id(&self) -> crate::theme::ThemeId {
        crate::theme::ThemeId::from_key(&self.theme)
    }

    /// 按配置算出调色板并设为当前主题
    pub fn apply_theme(&self, has_backdrop: bool) {
        let id = self.theme_id();
        let seed = crate::theme::seed_for(&crate::theme::ThemeCfg { id, overrides: &self.theme_colors, custom_dark: self.custom_dark });
        crate::theme::set_palette(crate::theme::Palette::from_seed(&seed, has_backdrop && id == crate::theme::ThemeId::Custom));
    }
}
