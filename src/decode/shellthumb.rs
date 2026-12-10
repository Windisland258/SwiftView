//! 读 Windows 资源管理器自己的缩略图缓存（thumbcache_*.db）。
//! 只取已缓存的（SIIGBF_INCACHEONLY），完全不读原图，几毫秒一张；
//! 在资源管理器里用“大图标”看过的文件夹基本都能命中。

use super::Rgba;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, HGDIOBJ, ReleaseDC,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_INCACHEONLY, SIIGBF_THUMBNAILONLY,
};
use windows::core::PCWSTR;

/// 取系统缓存里的缩略图；`want` 为期望的最长边（会尝试更大的档位）
pub fn cached(path: &Path, want: u32) -> Option<Rgba> {
    get(path, want, true)
}

/// 视频时长（秒），读系统属性 System.Media.Duration
pub fn duration(path: &Path) -> Option<f64> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let w: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let item: windows::Win32::UI::Shell::IShellItem2 = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).ok()?;
        let d = item.GetUInt64(&windows::Win32::Storage::EnhancedStorage::PKEY_Media_Duration).ok()?;
        (d > 0).then(|| d as f64 / 1e7)
    }
}

/// 视频帧率，读系统属性 System.Video.FrameRate（单位：帧 / 1000 秒）
pub fn frame_rate(path: &Path) -> Option<f64> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let w: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let item: windows::Win32::UI::Shell::IShellItem2 = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).ok()?;
        let f = item.GetUInt32(&windows::Win32::Storage::EnhancedStorage::PKEY_Video_FrameRate).ok()?;
        (f > 0).then(|| f as f64 / 1000.0)
    }
}

/// `cache_only = false` 时允许系统现场提取（视频封面走这条：由系统的视频缩略图处理程序取帧）
pub fn get(path: &Path, want: u32, cache_only: bool) -> Option<Rgba> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let w: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None).ok()?;
        let flags = if cache_only {
            SIIGBF_INCACHEONLY | SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK
        } else {
            SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK
        };
        // 资源管理器常见缓存档位：256（大图标）、768/1024（超大图标）、96
        let hbm = [want as i32, 256]
            .iter()
            .find_map(|&s| item.GetImage(SIZE { cx: s, cy: s }, flags).ok())?;
        let obj = HGDIOBJ(hbm.0);
        let mut bm = BITMAP::default();
        let ok = GetObjectW(obj, std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _)) != 0;
        let (bw, bh) = (bm.bmWidth, bm.bmHeight.abs());
        if !ok || bw <= 0 || bh <= 0 {
            let _ = DeleteObject(obj);
            return None;
        }
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: bw,
                biHeight: -bh, // 自上而下
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; bw as usize * bh as usize * 4];
        let dc = GetDC(None);
        let lines = GetDIBits(dc, hbm, 0, bh as u32, Some(px.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(obj);
        if lines != bh {
            return None;
        }
        let opaque = px.chunks_exact(4).all(|p| p[3] == 0);
        for p in px.chunks_exact_mut(4) {
            p.swap(0, 2);
            if opaque {
                p[3] = 255;
            }
        }
        Some(Rgba { width: bw as u32, height: bh as u32, pixels: px })
    }
}
