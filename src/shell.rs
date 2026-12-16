//! 与资源管理器互通：把文件拖到其他软件（OLE 拖放）、把文件放进剪贴板（可在资源管理器 / 微信里粘贴）。
//!
//! 数据对象用资源管理器自己的 `SHCreateDataObject` 生成，里面带 CF_HDROP、Shell IDList 等全部格式，
//! 接收方看到的和从资源管理器拖出来的一模一样。默认只允许“复制 / 链接”，按住 Shift 开始拖才是移动。
//! 拖入 / 粘贴 / 删除文件夹走系统的 IFileOperation：进度框、重名询问、回收站确认都和资源管理器一致。

use std::path::{Path, PathBuf};

#[cfg(windows)]
mod imp {
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, IDropSource, OleFlushClipboard, OleInitialize, OleSetClipboard};
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFindLastID, ILFree, SHCreateDataObject, SHDoDragDrop};
    use windows::core::PCWSTR;

    fn wide(p: &Path) -> Vec<u16> {
        p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
    }

    struct Pidl(*mut ITEMIDLIST);
    impl Drop for Pidl {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { ILFree(Some(self.0)) };
            }
        }
    }

    fn pidl(p: &Path) -> Result<Pidl, String> {
        let w = wide(p);
        let r = unsafe { ILCreateFromPathW(PCWSTR(w.as_ptr())) };
        if r.is_null() { Err(crate::tf!("找不到文件：{0}", p.display())) } else { Ok(Pidl(r)) }
    }

    /// 同一文件夹下的一组文件 → 资源管理器数据对象
    pub fn data_object(paths: &[PathBuf]) -> Result<IDataObject, String> {
        let first = paths.first().ok_or(crate::i18n::tr("没有文件"))?;
        let dir = first.parent().ok_or(crate::i18n::tr("无效路径"))?;
        let folder = pidl(dir)?;
        let items: Vec<Pidl> = paths.iter().filter(|p| p.parent() == Some(dir)).map(|p| pidl(p)).collect::<Result<_, _>>()?;
        let children: Vec<*const ITEMIDLIST> = items.iter().map(|i| unsafe { ILFindLastID(i.0) } as *const ITEMIDLIST).collect();
        unsafe { SHCreateDataObject::<_, IDataObject>(Some(folder.0), Some(&children), None::<&IDataObject>) }.map_err(|e| crate::tf!("无法创建拖放数据：{0}", e))
    }

    pub fn init() {
        unsafe {
            let _ = OleInitialize(None);
        }
    }

    pub fn drag(hwnd: Option<isize>, paths: &[PathBuf], allow_move: bool) -> Result<bool, String> {
        let obj = data_object(paths)?;
        let hwnd = hwnd.map(|h| HWND(h as *mut _));
        // pdsrc 传空：由系统提供默认拖放源（带拖动缩略图）
        match unsafe { SHDoDragDrop(hwnd, &obj, None::<&IDropSource>, if allow_move { DROPEFFECT_MOVE } else { DROPEFFECT_COPY | DROPEFFECT_LINK }) } {
            Ok(e) => Ok(e.0 != 0),
            Err(e) if e.code().0 == 0x0004_0101 => Ok(false), // DRAGDROP_S_CANCEL
            Err(e) => Err(crate::tf!("拖放失败：{0}", e)),
        }
    }

    pub fn copy_files(paths: &[PathBuf]) -> Result<(), String> {
        let obj = data_object(paths)?;
        unsafe {
            OleSetClipboard(&obj).map_err(|e| crate::tf!("复制失败：{0}", e))?;
            // 立刻把数据写进剪贴板，程序关掉后也能粘贴
            OleFlushClipboard().map_err(|e| crate::tf!("复制失败：{0}", e))?;
        }
        Ok(())
    }

    // ───────────── 资源管理器式文件操作（系统进度框 / 冲突询问 / 回收站确认都由系统负责） ─────────────

    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, TYMED_HGLOBAL};
    use windows::Win32::UI::Shell::{
        DragQueryFileW, FOF_ALLOWUNDO, FOF_NOCONFIRMMKDIR, FOF_RENAMEONCOLLISION, FOFX_ADDUNDORECORD, FileOperation, HDROP, IFileOperation, IShellItem, IShellItemArray, SHCreateItemFromParsingName,
        SHCreateShellItemArrayFromIDLists,
    };

    pub fn file_op(hwnd: Option<isize>, kind: super::OpKind, sources: &[PathBuf], dest: Option<&Path>) -> Result<bool, String> {
        unsafe {
            let co = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let r = (|| -> Result<bool, String> {
                let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
                if let Some(h) = hwnd {
                    let _ = op.SetOwnerWindow(HWND(h as *mut _));
                }
                let mut flags = FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR | FOFX_ADDUNDORECORD;
                // 粘贴到源文件所在的文件夹：和资源管理器一样自动生成“- 副本”
                if kind == super::OpKind::Copy && dest.is_some_and(|d| sources.iter().any(|s| s.parent() == Some(d))) {
                    flags |= FOF_RENAMEONCOLLISION;
                }
                op.SetOperationFlags(flags).map_err(|e| e.to_string())?;
                let pidls: Vec<Pidl> = sources.iter().map(|p| pidl(p)).collect::<Result<_, _>>()?;
                let raw: Vec<*const ITEMIDLIST> = pidls.iter().map(|p| p.0 as *const ITEMIDLIST).collect();
                let items: IShellItemArray = SHCreateShellItemArrayFromIDLists(&raw).map_err(|e| e.to_string())?;
                match (kind, dest) {
                    (super::OpKind::Delete, _) => op.DeleteItems(&items),
                    (k, Some(d)) => {
                        let w = wide(d);
                        let folder: IShellItem = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).map_err(|e| e.to_string())?;
                        if k == super::OpKind::Move { op.MoveItems(&items, &folder) } else { op.CopyItems(&items, &folder) }
                    }
                    _ => return Err(crate::i18n::tr("无效路径").into()),
                }
                .map_err(|e| e.to_string())?;
                match op.PerformOperations() {
                    Ok(()) => Ok(!op.GetAnyOperationsAborted().map(|b| b.as_bool()).unwrap_or(false)),
                    // 用户在系统对话框里点了取消
                    Err(e) if e.code().0 as u32 == 0x8027_0000 || e.code().0 as u32 == 0x8004_0101 || e.code().0 as u32 == 0x8007_04C7 => Ok(false),
                    Err(e) => Err(e.to_string()),
                }
            })();
            if co {
                CoUninitialize();
            }
            r
        }
    }

    /// 剪贴板里的文件（资源管理器里复制 / 剪切的）：(路径, 是否剪切)
    pub fn clipboard_files() -> Option<(Vec<PathBuf>, bool)> {
        use windows::Win32::System::Ole::{CF_HDROP, OleGetClipboard, ReleaseStgMedium};
        unsafe {
            let obj = OleGetClipboard().ok()?;
            let fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
            let mut med: STGMEDIUM = obj.GetData(&fmt).ok()?;
            let hdrop = HDROP(med.u.hGlobal.0);
            let n = DragQueryFileW(hdrop, u32::MAX, None);
            let mut out = Vec::new();
            for i in 0..n {
                let len = DragQueryFileW(hdrop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                DragQueryFileW(hdrop, i, Some(&mut buf));
                out.push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
            }
            ReleaseStgMedium(&mut med);
            let cut = preferred_effect(&obj).is_some_and(|e| e & 2 != 0);
            Some((out, cut))
        }
    }

    fn effect_format() -> u16 {
        unsafe { windows::Win32::System::DataExchange::RegisterClipboardFormatW(windows::core::w!("Preferred DropEffect")) as u16 }
    }

    unsafe fn preferred_effect(obj: &IDataObject) -> Option<u32> {
        use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
        use windows::Win32::System::Ole::ReleaseStgMedium;
        unsafe {
            let fmt = FORMATETC { cfFormat: effect_format(), ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
            let mut med = obj.GetData(&fmt).ok()?;
            let p = GlobalLock(med.u.hGlobal) as *const u32;
            let v = (!p.is_null()).then(|| *p);
            let _ = GlobalUnlock(med.u.hGlobal);
            ReleaseStgMedium(&mut med);
            v
        }
    }

    /// 剪切：和复制一样放进剪贴板，再标记“移动”，在资源管理器里粘贴就是移走
    pub fn cut_files(paths: &[PathBuf]) -> Result<(), String> {
        use windows::Win32::System::Memory::{GHND, GlobalAlloc, GlobalLock, GlobalUnlock};
        let obj = data_object(paths)?;
        unsafe {
            let h = GlobalAlloc(GHND, 4).map_err(|e| e.to_string())?;
            let p = GlobalLock(h) as *mut u32;
            if !p.is_null() {
                *p = 2; // DROPEFFECT_MOVE
            }
            let _ = GlobalUnlock(h);
            let fmt = FORMATETC { cfFormat: effect_format(), ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
            let med = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: windows::Win32::System::Com::STGMEDIUM_0 { hGlobal: h }, pUnkForRelease: std::mem::ManuallyDrop::new(None) };
            obj.SetData(&fmt, &med, true).map_err(|e| crate::tf!("复制失败：{0}", e))?;
            OleSetClipboard(&obj).map_err(|e| crate::tf!("复制失败：{0}", e))?;
            OleFlushClipboard().map_err(|e| crate::tf!("复制失败：{0}", e))?;
        }
        Ok(())
    }

    pub fn properties(hwnd: Option<isize>, paths: &[PathBuf]) -> Result<(), String> {
        use windows::Win32::UI::Shell::{SHMultiFileProperties, SHOP_FILEPATH, SHObjectProperties};
        if paths.len() == 1 {
            let w = wide(&paths[0]);
            let ok = unsafe { SHObjectProperties(hwnd.map(|h| HWND(h as *mut _)), SHOP_FILEPATH, PCWSTR(w.as_ptr()), PCWSTR::null()) };
            return if ok.as_bool() { Ok(()) } else { Err(crate::i18n::tr("无法打开属性").into()) };
        }
        let obj = data_object(paths)?;
        unsafe { SHMultiFileProperties(&obj, 0) }.map_err(|e| e.to_string())
    }

    pub fn open_with(hwnd: Option<isize>, path: &Path) -> Result<(), String> {
        use windows::Win32::UI::Shell::{OAIF_ALLOW_REGISTRATION, OAIF_EXEC, OPENASINFO, SHOpenWithDialog};
        let w = wide(path);
        let info = OPENASINFO { pcszFile: PCWSTR(w.as_ptr()), pcszClass: PCWSTR::null(), oaifInFlags: OAIF_EXEC | OAIF_ALLOW_REGISTRATION };
        match unsafe { SHOpenWithDialog(hwnd.map(|h| HWND(h as *mut _)), &info) } {
            Ok(()) => Ok(()),
            Err(e) if e.code().0 as u32 == 0x8007_04C7 => Ok(()), // 取消
            Err(e) => Err(e.to_string()),
        }
    }

    /// 鼠标在窗口客户区里的位置（物理像素）。外部拖入时窗口收不到鼠标移动，只能自己问
    pub fn cursor_in(hwnd: isize) -> Option<(f32, f32)> {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::Graphics::Gdi::ScreenToClient;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut p = POINT::default();
        unsafe {
            GetCursorPos(&mut p).ok()?;
            ScreenToClient(HWND(hwnd as *mut _), &mut p).ok().ok()?;
        }
        Some((p.x as f32, p.y as f32))
    }

    /// (Ctrl, Shift) 是否按着
    pub fn mods() -> (bool, bool) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_SHIFT};
        unsafe { (GetAsyncKeyState(VK_CONTROL.0 as i32) < 0, GetAsyncKeyState(VK_SHIFT.0 as i32) < 0) }
    }
}

/// 主线程启动时调用一次（拖放和剪贴板需要 OLE 单线程套间）
pub fn init() {
    #[cfg(windows)]
    imp::init();
}

/// 开始把文件拖到外部（阻塞到松开鼠标）。返回是否被接收方接收
pub fn drag_out(hwnd: Option<isize>, paths: &[PathBuf], allow_move: bool) -> Result<bool, String> {
    #[cfg(windows)]
    {
        imp::drag(hwnd, paths, allow_move)
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, paths, allow_move);
        log::info!("拖出 {} 个文件（仅 Windows 支持）", paths.len());
        Err(crate::i18n::tr("拖出到其他软件仅在 Windows 上可用").into())
    }
}

/// 把文件（不是图片内容）放进剪贴板
pub fn copy_files(paths: &[PathBuf]) -> Result<(), String> {
    #[cfg(windows)]
    {
        imp::copy_files(paths)
    }
    #[cfg(not(windows))]
    {
        let _ = paths;
        Err(crate::i18n::tr("复制文件仅在 Windows 上可用").into())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpKind {
    Copy,
    Move,
    /// 进回收站（文件夹）；放不进回收站时系统会先问
    Delete,
}

/// 复制 / 移动 / 删除一组文件或文件夹（阻塞，放后台线程调用）。返回 false = 用户取消了
pub fn file_op(hwnd: Option<isize>, kind: OpKind, sources: &[PathBuf], dest: Option<&Path>) -> Result<bool, String> {
    #[cfg(windows)]
    {
        imp::file_op(hwnd, kind, sources, dest)
    }
    #[cfg(not(windows))]
    {
        // 开发期在 Linux 上测试用：简单复制 / 移动
        let _ = hwnd;
        for s in sources {
            match (kind, dest) {
                (OpKind::Delete, _) => trash::delete(s).map_err(|e| e.to_string())?,
                (k, Some(d)) => {
                    let name = s.file_name().ok_or("bad name")?;
                    let to = if s.parent() == Some(d) { crate::ops::unique_dest(d, name) } else { d.join(name) };
                    if k == OpKind::Move {
                        std::fs::rename(s, &to).map_err(|e| e.to_string())?;
                    } else if s.is_dir() {
                        return Err("dir copy unsupported".into());
                    } else {
                        std::fs::copy(s, &to).map_err(|e| e.to_string())?;
                    }
                }
                _ => {}
            }
        }
        Ok(true)
    }
}

/// 剪贴板里的文件：(路径, 是否是剪切)
pub fn clipboard_files() -> Option<(Vec<PathBuf>, bool)> {
    #[cfg(windows)]
    {
        imp::clipboard_files()
    }
    #[cfg(not(windows))]
    {
        // 测试：SV_TEST_CLIP=路径1;路径2
        let v = std::env::var("SV_TEST_CLIP").ok()?;
        Some((v.split(';').map(PathBuf::from).collect(), false))
    }
}

pub fn cut_files(paths: &[PathBuf]) -> Result<(), String> {
    #[cfg(windows)]
    {
        imp::cut_files(paths)
    }
    #[cfg(not(windows))]
    {
        let _ = paths;
        Err(crate::i18n::tr("复制文件仅在 Windows 上可用").into())
    }
}

pub fn properties(hwnd: Option<isize>, paths: &[PathBuf]) -> Result<(), String> {
    #[cfg(windows)]
    {
        imp::properties(hwnd, paths)
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, paths);
        Err("Windows only".into())
    }
}

pub fn open_with(hwnd: Option<isize>, path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        imp::open_with(hwnd, path)
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, path);
        Err("Windows only".into())
    }
}

/// 鼠标在窗口客户区的位置（物理像素）
pub fn cursor_in(hwnd: Option<isize>) -> Option<(f32, f32)> {
    #[cfg(windows)]
    {
        imp::cursor_in(hwnd?)
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        None
    }
}

/// 此刻 (Ctrl, Shift) 是否按着（拖放时窗口收不到按键消息）
pub fn mods() -> (bool, bool) {
    #[cfg(windows)]
    {
        imp::mods()
    }
    #[cfg(not(windows))]
    {
        (false, false)
    }
}
