//! 与资源管理器互通：把文件拖到其他软件（OLE 拖放）、把文件放进剪贴板（可在资源管理器 / 微信里粘贴）。
//!
//! 数据对象用资源管理器自己的 `SHCreateDataObject` 生成，里面带 CF_HDROP、Shell IDList 等全部格式，
//! 接收方看到的和从资源管理器拖出来的一模一样。只允许“复制 / 链接”，避免被拖走（移动）。

use std::path::PathBuf;

#[cfg(windows)]
mod imp {
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_LINK, IDropSource, OleFlushClipboard, OleInitialize, OleSetClipboard};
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

    pub fn drag(hwnd: Option<isize>, paths: &[PathBuf]) -> Result<bool, String> {
        let obj = data_object(paths)?;
        let hwnd = hwnd.map(|h| HWND(h as *mut _));
        // pdsrc 传空：由系统提供默认拖放源（带拖动缩略图）
        match unsafe { SHDoDragDrop(hwnd, &obj, None::<&IDropSource>, DROPEFFECT_COPY | DROPEFFECT_LINK) } {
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
}

/// 主线程启动时调用一次（拖放和剪贴板需要 OLE 单线程套间）
pub fn init() {
    #[cfg(windows)]
    imp::init();
}

/// 开始把文件拖到外部（阻塞到松开鼠标）。返回是否被接收方接收
pub fn drag_out(hwnd: Option<isize>, paths: &[PathBuf]) -> Result<bool, String> {
    #[cfg(windows)]
    {
        imp::drag(hwnd, paths)
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, paths);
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
