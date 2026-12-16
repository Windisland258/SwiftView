//! 快捷键表：动作 ↔ 组合键。默认键全部在主键区（不依赖小键盘），用户改过的写进配置 `[keys]`。
//!
//! 作用域用位掩码：浏览(B) / 看图片(I) / 看视频(V)。同一个组合键只要作用域有交集就算冲突。
//! winit（看图）和 egui（浏览、录键）的按键都先换成同一套键名再查表。

use egui_winit::winit;
use std::collections::{BTreeMap, HashMap};

pub const B: u8 = 1; // 浏览
pub const I: u8 = 2; // 看图片
pub const V: u8 = 4; // 看视频
pub const VIEW: u8 = I | V;
pub const ALL: u8 = B | I | V;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Act {
    // 通用
    Delete,
    DeleteX,
    Rename,
    Copy,
    Undo,
    Settings,
    Pick,
    Help,
    // 浏览
    Search,
    SelectAll,
    Compare,
    Up,
    Down,
    Back,
    Forward,
    Address,
    Refresh,
    NewFolder,
    CopyPath,
    Cut,
    Paste,
    Properties,
    ViewGrid,
    ViewList,
    // 看图通用
    PrevFile,
    NextFile,
    First,
    Last,
    ToBrowser,
    Fullscreen,
    ZoomIn,
    ZoomOut,
    Fit,
    ActualSize,
    Drawer,
    Hud,
    Debug,
    // 图片
    PrevImage,
    NextImage,
    FullscreenF,
    ColorMgmt,
    RotateCw,
    RotateCcw,
    // 视频
    PlayPause,
    Back5,
    Fwd5,
    Back1,
    Fwd1,
    Back30,
    Fwd30,
    VolUp,
    VolDown,
    Mute,
    FrameFwd,
    FrameBack,
    SpeedUp,
    SpeedDown,
    SpeedReset,
    SpeedNext,
    SpeedPrev,
    Loop,
    ShotMarked,
    ShotClean,
    MarkAdd,
    MarkDel,
    MarkPrev,
    MarkNext,
    MarkCsv,
    ClipIn,
    ClipOut,
    ClipClear,
    ClipExport,
}

pub struct Def {
    pub act: Act,
    pub id: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub scope: u8,
    pub defaults: &'static [&'static str],
}

macro_rules! d {
    ($a:ident, $id:literal, $label:literal, $g:literal, $s:expr, [$($k:literal),*]) => {
        Def { act: Act::$a, id: $id, label: $label, group: $g, scope: $s, defaults: &[$($k),*] }
    };
}

pub const GROUPS: &[&str] = &["通用", "浏览", "看图", "图片", "视频播放", "截图与标记", "快剪"];

pub static DEFS: &[Def] = &[
    d!(Delete, "delete", "删除到回收站", "通用", ALL, ["Delete"]),
    d!(DeleteX, "delete_x", "删除（左手键，可在常规里关闭）", "通用", B | I, ["X"]),
    d!(Rename, "rename", "重命名", "通用", ALL, ["F2"]),
    d!(Copy, "copy", "复制（浏览：文件 · 看图：图片）", "通用", ALL, ["Ctrl+C"]),
    d!(Undo, "undo", "撤销", "通用", ALL, ["Ctrl+Z"]),
    d!(Settings, "settings", "设置", "通用", ALL, ["Ctrl+,"]),
    d!(Pick, "pick", "精选 / 取消精选", "通用", ALL, ["P"]),
    d!(Help, "help", "快捷键一览", "通用", ALL, ["F1"]),
    d!(Search, "search", "搜索文件名", "浏览", B, ["Ctrl+F"]),
    d!(SelectAll, "select_all", "全选", "浏览", B, ["Ctrl+A"]),
    d!(Compare, "compare", "对比所选图片（2~4 张）", "浏览", B, ["C"]),
    d!(Up, "up", "上一级文件夹", "浏览", B, ["Alt+Left", "Alt+Up", "Backspace"]),
    d!(Down, "down", "进入下一级文件夹（选中的 / 刚退出的）", "浏览", B, ["Alt+Right", "Alt+Down"]),
    d!(Back, "back", "后退（鼠标侧键）", "浏览", B, []),
    d!(Forward, "forward", "前进（鼠标侧键）", "浏览", B, []),
    d!(Address, "address", "编辑地址栏", "浏览", B, ["Ctrl+L", "F4"]),
    d!(Refresh, "refresh", "刷新", "浏览", B, ["F5"]),
    d!(NewFolder, "new_folder", "新建文件夹", "浏览", B, ["Ctrl+Shift+N"]),
    d!(CopyPath, "copy_path", "复制路径", "浏览", B, ["Ctrl+Shift+C"]),
    d!(Cut, "cut", "剪切文件", "浏览", B, ["Ctrl+X"]),
    d!(Paste, "paste", "粘贴文件", "浏览", B, ["Ctrl+V"]),
    d!(Properties, "properties", "属性", "浏览", B, ["Alt+Enter"]),
    d!(ViewGrid, "view_grid", "缩略图视图", "浏览", B, ["Ctrl+Shift+2"]),
    d!(ViewList, "view_list", "详细信息视图", "浏览", B, ["Ctrl+Shift+6"]),
    d!(PrevFile, "prev_file", "上一个文件", "看图", VIEW, ["PageUp"]),
    d!(NextFile, "next_file", "下一个文件", "看图", VIEW, ["PageDown"]),
    d!(First, "first", "第一个", "看图", VIEW, ["Home"]),
    d!(Last, "last", "最后一个", "看图", VIEW, ["End"]),
    d!(ToBrowser, "to_browser", "返回浏览", "看图", VIEW, ["Enter"]),
    d!(Fullscreen, "fullscreen", "全屏", "看图", VIEW, ["F11"]),
    d!(ZoomIn, "zoom_in", "放大", "看图", VIEW, ["="]),
    d!(ZoomOut, "zoom_out", "缩小", "看图", VIEW, ["-"]),
    d!(Fit, "fit", "适应窗口", "看图", VIEW, ["0", "R"]),
    d!(ActualSize, "actual", "1:1 原始大小", "看图", VIEW, ["Alt+1"]),
    d!(Drawer, "drawer", "Metadata 抽屉", "看图", VIEW, ["I"]),
    d!(Hud, "hud", "显示 / 隐藏 HUD", "看图", VIEW, ["Tab"]),
    d!(Debug, "debug", "调试信息", "看图", VIEW, ["F12"]),
    d!(PrevImage, "prev_image", "上一张", "图片", I, ["Left", "A", "Backspace"]),
    d!(NextImage, "next_image", "下一张", "图片", I, ["Right", "D", "Space"]),
    d!(FullscreenF, "fullscreen_f", "全屏", "图片", I, ["F"]),
    d!(ColorMgmt, "color_mgmt", "色彩管理开关", "图片", I, ["Ctrl+Shift+C"]),
    d!(RotateCw, "rotate_cw", "顺时针旋转 90°（仅查看）", "图片", I, ["Ctrl+R"]),
    d!(RotateCcw, "rotate_ccw", "逆时针旋转 90°（仅查看）", "图片", I, ["Ctrl+L"]),
    d!(PlayPause, "play_pause", "播放 / 暂停", "视频播放", V, ["Space"]),
    d!(Back5, "back5", "后退 5 秒", "视频播放", V, ["Left"]),
    d!(Fwd5, "fwd5", "前进 5 秒（长按 = 临时 3 倍速）", "视频播放", V, ["Right"]),
    d!(Back1, "back1", "后退 1 秒", "视频播放", V, ["Shift+Left"]),
    d!(Fwd1, "fwd1", "前进 1 秒", "视频播放", V, ["Shift+Right"]),
    d!(Back30, "back30", "后退 30 秒", "视频播放", V, ["Ctrl+Left"]),
    d!(Fwd30, "fwd30", "前进 30 秒", "视频播放", V, ["Ctrl+Right"]),
    d!(VolUp, "vol_up", "音量 +5%", "视频播放", V, ["Up"]),
    d!(VolDown, "vol_down", "音量 -5%", "视频播放", V, ["Down"]),
    d!(Mute, "mute", "静音", "视频播放", V, ["M"]),
    d!(FrameFwd, "frame_fwd", "前进一帧", "视频播放", V, ["F", "."]),
    d!(FrameBack, "frame_back", "后退一帧", "视频播放", V, [","]),
    d!(SpeedUp, "speed_up", "加速 0.1×", "视频播放", V, ["C"]),
    d!(SpeedDown, "speed_down", "减速 0.1×", "视频播放", V, ["X"]),
    d!(SpeedReset, "speed_reset", "恢复原速", "视频播放", V, ["Z"]),
    d!(SpeedNext, "speed_next", "倍速档位 +（0.5 / 1 / 1.5 / 2 / 3×）", "视频播放", V, ["Shift+."]),
    d!(SpeedPrev, "speed_prev", "倍速档位 -", "视频播放", V, ["Shift+,"]),
    d!(Loop, "loop", "循环播放", "视频播放", V, ["L"]),
    d!(ShotMarked, "shot_marked", "带时间轴截图", "截图与标记", V, ["S"]),
    d!(ShotClean, "shot_clean", "纯净截图", "截图与标记", V, ["Shift+S", "Ctrl+E"]),
    d!(MarkAdd, "mark_add", "打点（不截图）", "截图与标记", V, ["B"]),
    d!(MarkDel, "mark_del", "删除附近的标记", "截图与标记", V, ["Shift+B"]),
    d!(MarkPrev, "mark_prev", "上一个标记", "截图与标记", V, ["["]),
    d!(MarkNext, "mark_next", "下一个标记", "截图与标记", V, ["]"]),
    d!(MarkCsv, "mark_csv", "导出标记 CSV", "截图与标记", V, ["Ctrl+Shift+B"]),
    d!(ClipIn, "clip_in", "设入点", "快剪", V, ["Shift+I"]),
    d!(ClipOut, "clip_out", "设出点", "快剪", V, ["Shift+O"]),
    d!(ClipClear, "clip_clear", "清除入出点", "快剪", V, ["Ctrl+Shift+X"]),
    d!(ClipExport, "clip_export", "导出片段（ffmpeg 无损）", "快剪", V, ["Ctrl+Shift+E"]),
];

pub fn def(a: Act) -> &'static Def {
    DEFS.iter().find(|d| d.act == a).expect("every Act has a Def")
}

// ───────────────────────── 键名 ─────────────────────────

/// (键名, 显示名)。键名用于配置文件，显示名用于界面。
const KEYS: &[(&str, &str)] = &[
    ("A", "A"), ("B", "B"), ("C", "C"), ("D", "D"), ("E", "E"), ("F", "F"), ("G", "G"), ("H", "H"), ("I", "I"),
    ("J", "J"), ("K", "K"), ("L", "L"), ("M", "M"), ("N", "N"), ("O", "O"), ("P", "P"), ("Q", "Q"), ("R", "R"),
    ("S", "S"), ("T", "T"), ("U", "U"), ("V", "V"), ("W", "W"), ("X", "X"), ("Y", "Y"), ("Z", "Z"),
    ("0", "0"), ("1", "1"), ("2", "2"), ("3", "3"), ("4", "4"), ("5", "5"), ("6", "6"), ("7", "7"), ("8", "8"), ("9", "9"),
    ("F1", "F1"), ("F2", "F2"), ("F3", "F3"), ("F4", "F4"), ("F5", "F5"), ("F6", "F6"), ("F7", "F7"), ("F8", "F8"),
    ("F9", "F9"), ("F10", "F10"), ("F11", "F11"), ("F12", "F12"),
    ("Left", "←"), ("Right", "→"), ("Up", "↑"), ("Down", "↓"),
    ("PageUp", "PgUp"), ("PageDown", "PgDn"), ("Home", "Home"), ("End", "End"), ("Insert", "Ins"),
    ("Enter", "Enter"), ("Space", "Space"), ("Tab", "Tab"), ("Backspace", "Backspace"), ("Delete", "Del"),
    (",", ","), (".", "."), ("[", "["), ("]", "]"), ("-", "-"), ("=", "="), ("/", "/"), (";", ";"), ("'", "'"),
    ("`", "`"), ("\\", "\\"),
];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Chord {
    pub key: u8,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Chord {
    pub fn parse(s: &str) -> Option<Chord> {
        let (mut ctrl, mut shift, mut alt) = (false, false, false);
        let mut rest = s.trim();
        loop {
            if let Some(r) = rest.strip_prefix("Ctrl+") {
                ctrl = true;
                rest = r;
            } else if let Some(r) = rest.strip_prefix("Shift+") {
                shift = true;
                rest = r;
            } else if let Some(r) = rest.strip_prefix("Alt+") {
                alt = true;
                rest = r;
            } else {
                break;
            }
        }
        let key = KEYS.iter().position(|(n, _)| n.eq_ignore_ascii_case(rest))? as u8;
        Some(Chord { key, ctrl, shift, alt })
    }

    /// 写进配置文件的形式
    pub fn name(&self) -> String {
        self.join(KEYS[self.key as usize].0)
    }

    /// 界面上显示的形式
    pub fn label(&self) -> String {
        self.join(KEYS[self.key as usize].1)
    }

    fn join(&self, k: &str) -> String {
        let mut s = String::new();
        if self.ctrl {
            s.push_str("Ctrl+");
        }
        if self.shift {
            s.push_str("Shift+");
        }
        if self.alt {
            s.push_str("Alt+");
        }
        s.push_str(k);
        s
    }

    fn from_name(name: &str, ctrl: bool, shift: bool, alt: bool) -> Option<Chord> {
        let key = KEYS.iter().position(|(n, _)| *n == name)? as u8;
        Some(Chord { key, ctrl, shift, alt })
    }

    pub fn from_winit(code: winit::keyboard::KeyCode, ctrl: bool, shift: bool, alt: bool) -> Option<Chord> {
        Self::from_name(winit_name(code)?, ctrl, shift, alt)
    }

    pub fn from_egui(key: egui::Key, m: egui::Modifiers) -> Option<Chord> {
        Self::from_name(egui_name(key)?, m.ctrl || m.command, m.shift, m.alt)
    }
}

fn winit_name(c: winit::keyboard::KeyCode) -> Option<&'static str> {
    use winit::keyboard::KeyCode as K;
    Some(match c {
        K::KeyA => "A", K::KeyB => "B", K::KeyC => "C", K::KeyD => "D", K::KeyE => "E", K::KeyF => "F",
        K::KeyG => "G", K::KeyH => "H", K::KeyI => "I", K::KeyJ => "J", K::KeyK => "K", K::KeyL => "L",
        K::KeyM => "M", K::KeyN => "N", K::KeyO => "O", K::KeyP => "P", K::KeyQ => "Q", K::KeyR => "R",
        K::KeyS => "S", K::KeyT => "T", K::KeyU => "U", K::KeyV => "V", K::KeyW => "W", K::KeyX => "X",
        K::KeyY => "Y", K::KeyZ => "Z",
        K::Digit0 => "0", K::Digit1 => "1", K::Digit2 => "2", K::Digit3 => "3", K::Digit4 => "4",
        K::Digit5 => "5", K::Digit6 => "6", K::Digit7 => "7", K::Digit8 => "8", K::Digit9 => "9",
        K::F1 => "F1", K::F2 => "F2", K::F3 => "F3", K::F4 => "F4", K::F5 => "F5", K::F6 => "F6",
        K::F7 => "F7", K::F8 => "F8", K::F9 => "F9", K::F10 => "F10", K::F11 => "F11", K::F12 => "F12",
        K::ArrowLeft => "Left", K::ArrowRight => "Right", K::ArrowUp => "Up", K::ArrowDown => "Down",
        K::PageUp => "PageUp", K::PageDown => "PageDown", K::Home => "Home", K::End => "End", K::Insert => "Insert",
        K::Enter | K::NumpadEnter => "Enter", K::Space => "Space", K::Tab => "Tab", K::Backspace => "Backspace",
        K::Delete => "Delete", K::Comma => ",", K::Period => ".", K::BracketLeft => "[", K::BracketRight => "]",
        K::Minus | K::NumpadSubtract => "-", K::Equal | K::NumpadAdd => "=", K::Slash => "/", K::Semicolon => ";",
        K::Quote => "'", K::Backquote => "`", K::Backslash => "\\",
        K::Numpad0 => "0", K::Numpad1 => "1", K::Numpad2 => "2", K::Numpad3 => "3", K::Numpad4 => "4",
        K::Numpad5 => "5", K::Numpad6 => "6", K::Numpad7 => "7", K::Numpad8 => "8", K::Numpad9 => "9",
        _ => return None,
    })
}

fn egui_name(k: egui::Key) -> Option<&'static str> {
    use egui::Key as K;
    Some(match k {
        K::A => "A", K::B => "B", K::C => "C", K::D => "D", K::E => "E", K::F => "F", K::G => "G", K::H => "H",
        K::I => "I", K::J => "J", K::K => "K", K::L => "L", K::M => "M", K::N => "N", K::O => "O", K::P => "P",
        K::Q => "Q", K::R => "R", K::S => "S", K::T => "T", K::U => "U", K::V => "V", K::W => "W", K::X => "X",
        K::Y => "Y", K::Z => "Z",
        K::Num0 => "0", K::Num1 => "1", K::Num2 => "2", K::Num3 => "3", K::Num4 => "4", K::Num5 => "5",
        K::Num6 => "6", K::Num7 => "7", K::Num8 => "8", K::Num9 => "9",
        K::F1 => "F1", K::F2 => "F2", K::F3 => "F3", K::F4 => "F4", K::F5 => "F5", K::F6 => "F6", K::F7 => "F7",
        K::F8 => "F8", K::F9 => "F9", K::F10 => "F10", K::F11 => "F11", K::F12 => "F12",
        K::ArrowLeft => "Left", K::ArrowRight => "Right", K::ArrowUp => "Up", K::ArrowDown => "Down",
        K::PageUp => "PageUp", K::PageDown => "PageDown", K::Home => "Home", K::End => "End", K::Insert => "Insert",
        K::Enter => "Enter", K::Space => "Space", K::Tab => "Tab", K::Backspace => "Backspace", K::Delete => "Delete",
        K::Comma => ",", K::Period => ".", K::OpenBracket => "[", K::CloseBracket => "]", K::Minus => "-",
        K::Equals | K::Plus => "=", K::Slash => "/", K::Semicolon => ";", K::Quote => "'", K::Backtick => "`",
        K::Backslash => "\\",
        _ => return None,
    })
}

// ───────────────────────── 表 ─────────────────────────

pub struct Keymap {
    /// 每个动作当前生效的组合键
    pub binds: HashMap<Act, Vec<Chord>>,
    index: HashMap<Chord, Vec<Act>>,
}

impl Keymap {
    /// 默认键 + 配置里的覆盖（`overrides`：动作 id → 键名列表；空列表 = 解除绑定）
    pub fn build(overrides: &BTreeMap<String, Vec<String>>) -> Self {
        let mut binds = HashMap::new();
        for d in DEFS {
            let names: Vec<&str> = match overrides.get(d.id) {
                Some(v) => v.iter().map(String::as_str).collect(),
                None => d.defaults.to_vec(),
            };
            let chords: Vec<Chord> = names.iter().filter_map(|n| Chord::parse(n)).collect();
            binds.insert(d.act, chords);
        }
        let mut index: HashMap<Chord, Vec<Act>> = HashMap::new();
        for (a, cs) in &binds {
            for c in cs {
                index.entry(*c).or_default().push(*a);
            }
        }
        Self { binds, index }
    }

    /// 在某个界面（B / I / V）里按下 chord 对应的动作
    pub fn lookup(&self, chord: Chord, ctx: u8) -> Option<Act> {
        let acts = self.index.get(&chord)?;
        // 作用域越窄越优先（视频里的 Space 先于通用）
        acts.iter().filter(|a| def(**a).scope & ctx != 0).min_by_key(|a| def(**a).scope.count_ones()).copied()
    }

    /// 与 (act, chord) 冲突的其他动作
    pub fn conflicts(&self, act: Act, chord: Chord) -> Vec<Act> {
        let s = def(act).scope;
        self.index
            .get(&chord)
            .map(|v| v.iter().filter(|o| **o != act && def(**o).scope & s != 0).copied().collect())
            .unwrap_or_default()
    }

    pub fn has_conflicts(&self) -> bool {
        self.binds.iter().any(|(a, cs)| cs.iter().any(|c| !self.conflicts(*a, *c).is_empty()))
    }

    /// 界面提示用：某动作的第一个键
    pub fn hint(&self, act: Act) -> String {
        self.binds.get(&act).and_then(|v| v.first()).map(|c| c.label()).unwrap_or_default()
    }
}

/// 把某动作的新键列表写进覆盖表（与默认相同则删除覆盖项，配置文件保持干净）
pub fn set_binding(overrides: &mut BTreeMap<String, Vec<String>>, act: Act, chords: &[Chord]) {
    let d = def(act);
    let names: Vec<String> = chords.iter().map(|c| c.name()).collect();
    let defaults: Vec<String> = d.defaults.iter().filter_map(|n| Chord::parse(n)).map(|c| c.name()).collect();
    if names == defaults {
        overrides.remove(d.id);
    } else {
        overrides.insert(d.id.to_string(), names);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_have_no_conflicts() {
        let k = Keymap::build(&BTreeMap::new());
        for (a, cs) in &k.binds {
            for c in cs {
                let c2 = k.conflicts(*a, *c);
                assert!(c2.is_empty(), "{:?} {} 与 {:?} 冲突", a, c.label(), c2);
            }
        }
        for d in DEFS {
            assert_eq!(k.binds[&d.act].len(), d.defaults.len(), "{} 有无法解析的默认键", d.id);
        }
    }

    #[test]
    fn parse_roundtrip() {
        for s in ["Ctrl+Shift+B", "Shift+S", "[", "Ctrl+,", "Alt+Up", "F11"] {
            assert_eq!(Chord::parse(s).unwrap().name(), s);
        }
    }

    #[test]
    fn narrow_scope_wins() {
        let k = Keymap::build(&BTreeMap::new());
        let space = Chord::parse("Space").unwrap();
        assert_eq!(k.lookup(space, V), Some(Act::PlayPause));
        assert_eq!(k.lookup(space, I), Some(Act::NextImage));
        assert_eq!(k.lookup(Chord::parse("X").unwrap(), V), Some(Act::SpeedDown));
        assert_eq!(k.lookup(Chord::parse("X").unwrap(), I), Some(Act::DeleteX));
    }
}
