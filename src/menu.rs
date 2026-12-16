//! 右键菜单（看图与浏览模式共用）与重命名对话框。

use crate::theme::{self as t, font};
use egui::{Button, RichText, Ui};

#[derive(Clone, Debug, PartialEq)]
pub enum MenuAction {
    Open,
    Reveal,
    CopyImage,
    CopyPath,
    Rename,
    Delete,
    MoveTo(usize),
    CopyTo(usize),
    SetSlot(usize),
    ShotMarked,
    ShotClean,
    ExportMarkers,
    AddFavorite,
    Browse,
    Settings,
    /// 精选 / 取消精选
    Pick,
    /// 对比所选（2~4 张）
    Compare,
    /// 复制文件本身（可在资源管理器 / 聊天软件里粘贴）
    CopyFiles,
    /// 剪切（在资源管理器或本程序里粘贴 = 移动）
    Cut,
    /// 系统属性对话框
    Properties,
    /// 系统“打开方式”
    OpenWith,
}

pub struct MenuCtx<'a> {
    /// 1~9 归类目录的显示名（None = 未设置）
    pub slots: &'a [Option<String>; 9],
    pub is_dir: bool,
    pub in_viewer: bool,
    pub is_video: bool,
    pub keymap: &'a crate::keymap::Keymap,
    pub picked: bool,
}

fn item(ui: &mut Ui, label: &str, shortcut: &str) -> bool {
    let w = 220.0;
    let r = ui.add_sized(
        [w, 26.0],
        Button::new(RichText::new(label).font(font(13.0)))
            .shortcut_text(RichText::new(shortcut).font(font(11.5)).color(t::text3()))
            .frame_when_inactive(false),
    );
    r.clicked()
}

/// 菜单内容；点击某项返回对应动作
pub fn file_menu(ui: &mut Ui, c: &MenuCtx) -> Option<MenuAction> {
    ui.set_min_width(200.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut out = None;
    if c.is_dir {
        if item(ui, crate::i18n::tr("打开文件夹"), "Enter") {
            out = Some(MenuAction::Open);
        }
        if item(ui, crate::i18n::tr("在资源管理器中显示"), "") {
            out = Some(MenuAction::Reveal);
        }
        if item(ui, crate::i18n::tr("复制路径"), "") {
            out = Some(MenuAction::CopyPath);
        }
        if item(ui, crate::i18n::tr("加入收藏"), "") {
            out = Some(MenuAction::AddFavorite);
        }
        use crate::keymap::Act;
        let k = |a: Act| c.keymap.hint(a);
        ui.separator();
        if cfg!(windows) {
            if item(ui, crate::i18n::tr("剪切"), &k(Act::Cut)) {
                out = Some(MenuAction::Cut);
            }
            if item(ui, crate::i18n::tr("复制§文件夹"), "") {
                out = Some(MenuAction::CopyFiles);
            }
        }
        if item(ui, crate::i18n::tr("重命名"), &k(Act::Rename)) {
            out = Some(MenuAction::Rename);
        }
        if item(ui, crate::i18n::tr("删除到回收站"), &k(Act::Delete)) {
            out = Some(MenuAction::Delete);
        }
        if cfg!(windows) {
            ui.separator();
            if item(ui, crate::i18n::tr("属性"), &k(Act::Properties)) {
                out = Some(MenuAction::Properties);
            }
        }
        return out;
    }
    if !c.in_viewer && item(ui, crate::i18n::tr("打开"), "Enter") {
        out = Some(MenuAction::Open);
    }
    use crate::keymap::Act;
    let k = |a: Act| c.keymap.hint(a);
    if c.is_video {
        if c.in_viewer {
            if item(ui, crate::i18n::tr("截图（带时间轴）"), &k(Act::ShotMarked)) {
                out = Some(MenuAction::ShotMarked);
            }
            if item(ui, crate::i18n::tr("纯净截图"), &k(Act::ShotClean)) {
                out = Some(MenuAction::ShotClean);
            }
        }
        if item(ui, crate::i18n::tr("导出标记 CSV"), &k(Act::MarkCsv)) {
            out = Some(MenuAction::ExportMarkers);
        }
        ui.separator();
    }
    if item(ui, if c.picked { crate::i18n::tr("取消精选") } else { crate::i18n::tr("精选§动作") }, &k(Act::Pick)) {
        out = Some(MenuAction::Pick);
    }
    ui.separator();
    if item(ui, if c.is_video { crate::i18n::tr("复制当前画面") } else { crate::i18n::tr("复制图片") }, &k(Act::Copy)) {
        out = Some(MenuAction::CopyImage);
    }
    if cfg!(windows) && !c.in_viewer && item(ui, crate::i18n::tr("剪切"), &k(Act::Cut)) {
        out = Some(MenuAction::Cut);
    }
    if cfg!(windows) && item(ui, crate::i18n::tr("复制文件"), "") {
        out = Some(MenuAction::CopyFiles);
    }
    let hint = if c.in_viewer { String::new() } else { k(Act::CopyPath) };
    if item(ui, crate::i18n::tr("复制文件路径"), &hint) {
        out = Some(MenuAction::CopyPath);
    }
    if item(ui, crate::i18n::tr("在资源管理器中显示"), "") {
        out = Some(MenuAction::Reveal);
    }
    ui.separator();
    if item(ui, crate::i18n::tr("重命名"), &k(Act::Rename)) {
        out = Some(MenuAction::Rename);
    }
    for (label, copy) in [(crate::i18n::tr("移动到"), false), (crate::i18n::tr("复制到"), true)] {
        let w = 220.0;
        let b = Button::new(RichText::new(label).font(font(13.0)))
            .right_text(egui::containers::menu::SubMenuButton::arrow_atom(Some(t::text3())))
            .frame_when_inactive(false)
            .min_size(egui::vec2(w, 26.0));
        egui::containers::menu::SubMenuButton::from_button(b).ui(ui, |ui| {
            if let Some(a) = slot_list(ui, c, copy) {
                out = Some(a);
            }
        });
    }
    if item(ui, crate::i18n::tr("删除到回收站"), &k(Act::Delete)) {
        out = Some(MenuAction::Delete);
    }
    ui.separator();
    if cfg!(windows) {
        if item(ui, crate::i18n::tr("打开方式…"), "") {
            out = Some(MenuAction::OpenWith);
        }
        let hint = if c.in_viewer { String::new() } else { k(Act::Properties) };
        if item(ui, crate::i18n::tr("属性"), &hint) {
            out = Some(MenuAction::Properties);
        }
    }
    if c.in_viewer && item(ui, crate::i18n::tr("浏览文件夹"), &k(Act::ToBrowser)) {
        out = Some(MenuAction::Browse);
    }
    if item(ui, crate::i18n::tr("设置…§菜单"), &k(Act::Settings)) {
        out = Some(MenuAction::Settings);
    }
    out
}

/// 多选时的右键菜单
pub fn batch_menu(ui: &mut Ui, c: &MenuCtx, n: usize, can_compare: bool, all_picked: bool) -> Option<MenuAction> {
    ui.set_min_width(200.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    use crate::keymap::Act;
    let k = |a: Act| c.keymap.hint(a);
    let mut out = None;
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.label(RichText::new(crate::tf!("已选 {0} 项", n)).font(font(12.0)).color(t::text3()));
    });
    ui.add_space(4.0);
    if can_compare && item(ui, &crate::tf!("对比这 {0} 张", n), &k(Act::Compare)) {
        out = Some(MenuAction::Compare);
    }
    if item(ui, if all_picked { crate::i18n::tr("取消精选") } else { crate::i18n::tr("全部精选") }, &k(Act::Pick)) {
        out = Some(MenuAction::Pick);
    }
    if cfg!(windows) && item(ui, crate::i18n::tr("剪切"), &k(Act::Cut)) {
        out = Some(MenuAction::Cut);
    }
    if cfg!(windows) && item(ui, crate::i18n::tr("复制文件"), &k(Act::Copy)) {
        out = Some(MenuAction::CopyFiles);
    }
    if item(ui, crate::i18n::tr("复制文件路径"), &k(Act::CopyPath)) {
        out = Some(MenuAction::CopyPath);
    }
    ui.separator();
    for (label, copy) in [(crate::i18n::tr("移动到"), false), (crate::i18n::tr("复制到"), true)] {
        let b = Button::new(RichText::new(label).font(font(13.0)))
            .right_text(egui::containers::menu::SubMenuButton::arrow_atom(Some(t::text3())))
            .frame_when_inactive(false)
            .min_size(egui::vec2(220.0, 26.0));
        egui::containers::menu::SubMenuButton::from_button(b).ui(ui, |ui| {
            if let Some(a) = slot_list(ui, c, copy) {
                out = Some(a);
            }
        });
    }
    if item(ui, &crate::tf!("删除 {0} 项到回收站", n), &k(Act::Delete)) {
        out = Some(MenuAction::Delete);
    }
    if cfg!(windows) {
        ui.separator();
        if item(ui, crate::i18n::tr("属性"), &k(Act::Properties)) {
            out = Some(MenuAction::Properties);
        }
    }
    out
}

/// 空白处右键（浏览当前文件夹）
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BgAction {
    Paste,
    NewFolder,
    Refresh,
    OpenInExplorer,
    CopyPath,
    SelectAll,
    Properties,
}

pub fn background_menu(ui: &mut Ui, keymap: &crate::keymap::Keymap, can_paste: bool) -> Option<BgAction> {
    ui.set_min_width(200.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    use crate::keymap::Act;
    let k = |a: Act| keymap.hint(a);
    let mut out = None;
    if cfg!(windows) || can_paste {
        let r = ui.add_enabled_ui(can_paste, |ui| item(ui, crate::i18n::tr("粘贴"), &k(Act::Paste))).inner;
        if r {
            out = Some(BgAction::Paste);
        }
    }
    if item(ui, crate::i18n::tr("新建文件夹"), &k(Act::NewFolder)) {
        out = Some(BgAction::NewFolder);
    }
    ui.separator();
    if item(ui, crate::i18n::tr("全选"), &k(Act::SelectAll)) {
        out = Some(BgAction::SelectAll);
    }
    if item(ui, crate::i18n::tr("刷新"), &k(Act::Refresh)) {
        out = Some(BgAction::Refresh);
    }
    ui.separator();
    if item(ui, crate::i18n::tr("在资源管理器中打开"), "") {
        out = Some(BgAction::OpenInExplorer);
    }
    if item(ui, crate::i18n::tr("复制文件夹路径"), "") {
        out = Some(BgAction::CopyPath);
    }
    if cfg!(windows) && item(ui, crate::i18n::tr("属性"), &k(Act::Properties)) {
        out = Some(BgAction::Properties);
    }
    out
}

fn slot_list(ui: &mut Ui, c: &MenuCtx, copy: bool) -> Option<MenuAction> {
    ui.set_min_width(220.0);
    let mut out = None;
    for (i, s) in c.slots.iter().enumerate() {
        let key = if copy { format!("Shift+{}", i + 1) } else { format!("{}", i + 1) };
        match s {
            Some(name) => {
                if item(ui, name, &key) {
                    out = Some(if copy { MenuAction::CopyTo(i) } else { MenuAction::MoveTo(i) });
                }
            }
            None => {
                if item(ui, &crate::tf!("设置归类目录 {0}…", i + 1), &format!("Ctrl+{}", i + 1)) {
                    out = Some(MenuAction::SetSlot(i));
                }
            }
        }
    }
    out
}

// ───────────────────────── 重命名 ─────────────────────────

pub struct RenameState {
    pub path: std::path::PathBuf,
    pub text: String,
    pub first: bool,
    pub error: Option<String>,
}

pub enum RenameOut {
    None,
    Cancel,
    Commit(String),
}

pub fn rename_dialog(ctx: &egui::Context, st: &mut RenameState) -> RenameOut {
    let mut out = RenameOut::None;
    let modal = egui::Modal::new(egui::Id::unique("rename-modal"))
        .frame(egui::Frame::new().fill(t::dialog()).stroke(t::hairline()).corner_radius(t::r_md()).inner_margin(20))
        .show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new(crate::i18n::tr("重命名")).font(font(15.0)).strong());
            ui.add_space(12.0);
            let te = egui::TextEdit::singleline(&mut st.text)
                .font(font(14.0))
                .desired_width(f32::INFINITY)
                .margin(egui::vec2(10.0, 7.0));
            let mut r = te.show(ui);
            if st.first {
                st.first = false;
                r.response.request_focus();
                // 默认只选中文件名主体，不含扩展名（文件夹全选）
                let stem = if st.path.is_dir() { st.text.chars().count() } else { st.text[..st.text.rfind('.').unwrap_or(st.text.len())].chars().count() };
                let range = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(stem));
                r.state.cursor.set_char_range(Some(range));
                r.state.store(ui.ctx(), r.response.id);
            }
            if let Some(e) = &st.error {
                ui.add_space(6.0);
                ui.label(RichText::new(e).font(font(12.0)).color(t::warn()));
            }
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ok = ui.add(Button::new(RichText::new(crate::i18n::tr("确定")).font(font(13.0)).color(t::on_accent())).fill(t::accent()).min_size(egui::vec2(72.0, 30.0)));
                    if ok.clicked() {
                        out = RenameOut::Commit(st.text.trim().to_string());
                    }
                    if ui.add(Button::new(RichText::new(crate::i18n::tr("取消")).font(font(13.0))).min_size(egui::vec2(72.0, 30.0))).clicked() {
                        out = RenameOut::Cancel;
                    }
                });
            });
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                out = RenameOut::Commit(st.text.trim().to_string());
            }
        });
    if modal.should_close() && matches!(out, RenameOut::None) {
        out = RenameOut::Cancel;
    }
    out
}

/// 在资源管理器中定位文件
pub fn reveal(path: &std::path::Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let arg = if path.is_dir() { format!("\"{}\"", path.display()) } else { format!("/select,\"{}\"", path.display()) };
        let _ = std::process::Command::new("explorer.exe").raw_arg(arg).spawn();
    }
    #[cfg(not(windows))]
    {
        let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    }
}
