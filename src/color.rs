//! ICC 色彩管理：源 ICC（内嵌，无则 sRGB）→ 当前显示器 ICC，qcms 在解码线程完成。

use crate::decode::DecodedImage;
use parking_lot::RwLock;
use qcms::{DataType, Intent, Profile, Transform};
use rayon::prelude::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct ColorCtx {
    pub enabled: AtomicBool,
    display: RwLock<Option<Arc<Vec<u8>>>>,
}

impl ColorCtx {
    pub fn new(enabled: bool) -> Arc<Self> {
        Arc::new(Self { enabled: AtomicBool::new(enabled), display: RwLock::new(None) })
    }

    /// 设置显示器 ICC；返回是否发生了变化
    pub fn set_display(&self, icc: Option<Vec<u8>>) -> bool {
        let mut d = self.display.write();
        let same = match (&*d, &icc) {
            (Some(a), Some(b)) => a.as_slice() == b.as_slice(),
            (None, None) => true,
            _ => false,
        };
        if !same {
            *d = icc.map(Arc::new);
        }
        !same
    }

    pub fn display_name(&self) -> Option<String> {
        self.display.read().as_deref().and_then(|v| crate::meta::icc::description(v))
    }

    /// 在解码线程里就地转换像素
    pub fn apply(&self, img: &mut DecodedImage) {
        if !self.enabled.load(Ordering::Relaxed) {
            return;
        }
        let display = self.display.read().clone();
        let src_is_srgb = img.icc.as_deref().is_none_or(|b| {
            crate::meta::icc::description(b).is_some_and(|d| d.to_ascii_lowercase().starts_with("srgb"))
        });
        if src_is_srgb && display.is_none() {
            return; // sRGB → sRGB，无需转换
        }
        let src = match img.icc.as_deref().and_then(|b| Profile::new_from_slice(b, false)) {
            Some(p) => p,
            None => Profile::new_sRGB(),
        };
        let mut dst = match display.as_deref().and_then(|b| Profile::new_from_slice(b, false)) {
            Some(p) => p,
            None => Profile::new_sRGB(),
        };
        if src.is_sRGB() && dst.is_sRGB() {
            return;
        }
        dst.precache_output_transform();
        let Some(xf) = Transform::new(&src, &dst, DataType::RGBA8, Intent::Perceptual) else {
            log::warn!("无法创建 ICC 变换，按原样显示");
            return;
        };
        let t = std::time::Instant::now();
        apply_par(&xf, &mut img.full.pixels);
        if let Some(p) = img.preview.as_mut() {
            apply_par(&xf, &mut p.pixels);
        }
        if let Some(frames) = img.anim.as_mut() {
            for f in frames.iter_mut().skip(1) {
                apply_par(&xf, &mut f.0.pixels);
            }
        }
        img.color_managed = true;
        log::info!("ICC 转换 {:?}", t.elapsed());
    }
}

fn apply_par(xf: &Transform, px: &mut [u8]) {
    px.par_chunks_mut(1 << 20).for_each(|c| xf.apply(c));
}

/// 读取窗口所在显示器的 ICC（Windows：GetICMProfileW）
#[cfg(windows)]
pub fn monitor_icc(device_name: &str) -> Option<Vec<u8>> {
    use windows::Win32::Graphics::Gdi::{CreateDCW, DeleteDC};
    use windows::Win32::UI::ColorSystem::GetICMProfileW;
    use windows::core::{PCWSTR, PWSTR, w};
    let name: Vec<u16> = device_name.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let hdc = CreateDCW(w!("DISPLAY"), PCWSTR(name.as_ptr()), PCWSTR::null(), None);
        if hdc.is_invalid() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = GetICMProfileW(hdc, &mut len, Some(PWSTR(buf.as_mut_ptr()))).as_bool();
        let _ = DeleteDC(hdc);
        if !ok {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let path = String::from_utf16_lossy(&buf[..end]);
        log::info!("显示器 {device_name} ICC: {path}");
        std::fs::read(path).ok()
    }
}

/// 主显示器的 ICC（窗口还没建时先用它；窗口落在别的屏幕上会再校正）
#[cfg(windows)]
pub fn primary_monitor_icc() -> Option<Vec<u8>> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MONITORINFOEXW, MonitorFromPoint};
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    let ok = unsafe { GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), &mut mi as *mut _ as *mut MONITORINFO) }.as_bool();
    let end = mi.szDevice.iter().position(|&c| c == 0).unwrap_or(mi.szDevice.len());
    if ok { monitor_icc(&String::from_utf16_lossy(&mi.szDevice[..end])) } else { None }
}

#[cfg(not(windows))]
pub fn primary_monitor_icc() -> Option<Vec<u8>> {
    None
}

#[cfg(not(windows))]
pub fn monitor_icc(_device_name: &str) -> Option<Vec<u8>> {
    None
}
