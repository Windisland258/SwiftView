//! 窗口放哪儿、开多大：按图片尺寸算、保证完整落在某块屏幕的工作区（不含任务栏）里。全部是物理像素。

use egui_winit::winit::monitor::MonitorHandle;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    fn overlap(&self, o: &Rect) -> i64 {
        let w = (self.x + self.w as i32).min(o.x + o.w as i32) - self.x.max(o.x);
        let h = (self.y + self.h as i32).min(o.y + o.h as i32) - self.y.max(o.y);
        w.max(0) as i64 * h.max(0) as i64
    }

    pub fn center(&self) -> (i32, i32) {
        (self.x + self.w as i32 / 2, self.y + self.h as i32 / 2)
    }
}

/// 图片窗口最多占工作区的比例（留出一圈桌面，看得出是个窗口）
const IMAGE_MAX: f64 = 0.88;
/// 小图放大时最多放到工作区的这个比例
const SMALL_TARGET: f64 = 0.45;

/// 以 (cx, cy) 为中心放一个 w×h 的窗口，整个收进 area
fn place(cx: i32, cy: i32, w: u32, h: u32, area: Rect) -> Rect {
    let (w, h) = (w.min(area.w), h.min(area.h));
    let x = (cx - w as i32 / 2).clamp(area.x, area.x + (area.w - w) as i32);
    let y = (cy - h as i32 / 2).clamp(area.y, area.y + (area.h - h) as i32);
    Rect::new(x, y, w, h)
}

pub fn centered(w: u32, h: u32, area: Rect) -> Rect {
    let (cx, cy) = area.center();
    place(cx, cy, w, h, area)
}

/// 窗口贴合图片：大图等比缩到工作区的 88% 以内，小图适当放大（不超过 `upscale` 倍），居中。
/// 太小或太细长的图保底 520×380（按屏幕缩放换算），否则按钮放不下。
pub fn fit_image(img: (u32, u32), area: Rect, scale: f64, upscale: f64) -> Rect {
    let (iw, ih) = (img.0.max(1) as f64, img.1.max(1) as f64);
    let (mw, mh) = (area.w as f64 * IMAGE_MAX, area.h as f64 * IMAGE_MAX);
    let fit = (mw / iw).min(mh / ih);
    let k = if fit <= 1.0 { fit } else { (fit * SMALL_TARGET / IMAGE_MAX).clamp(1.0, upscale.max(1.0)) };
    let w = (iw * k).round().max((520.0 * scale).min(mw));
    let h = (ih * k).round().max((380.0 * scale).min(mh));
    centered(w as u32, h as u32, area)
}

/// 没有记录时的默认大小：约 1360×860，且不超过屏幕的 70% × 75%
pub fn default_rect(area: Rect, scale: f64) -> Rect {
    let w = (1360.0 * scale).min(area.w as f64 * 0.70);
    let h = (860.0 * scale).min(area.h as f64 * 0.75);
    centered(w as u32, h as u32, area)
}

/// 上次的位置：重叠最多的那块屏幕，超出的部分推回来；哪块屏幕都不沾边时返回 None
pub fn restore(saved: Rect, areas: &[Rect]) -> Option<Rect> {
    let a = areas.iter().max_by_key(|a| a.overlap(&saved)).filter(|a| a.overlap(&saved) > 0)?;
    let (cx, cy) = saved.center();
    Some(place(cx, cy, saved.w, saved.h, *a))
}

/// 换个大小，中心尽量不动
pub fn recenter(old: Rect, w: u32, h: u32, area: Rect) -> Rect {
    let (cx, cy) = old.center();
    place(cx, cy, w, h, area)
}

/// 显示器工作区（Windows 上扣掉任务栏）
pub fn work_area(m: &MonitorHandle) -> Rect {
    let (p, s) = (m.position(), m.size());
    let full = Rect::new(p.x, p.y, s.width, s.height);
    #[cfg(windows)]
    {
        use egui_winit::winit::platform::windows::MonitorHandleExtWindows;
        use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO};
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if unsafe { GetMonitorInfoW(HMONITOR(m.hmonitor() as *mut _), &mut mi) }.as_bool() {
            let r = mi.rcWork;
            if r.right > r.left && r.bottom > r.top {
                return Rect::new(r.left, r.top, (r.right - r.left) as u32, (r.bottom - r.top) as u32);
            }
        }
    }
    full
}

/// 鼠标所在的显示器（双击图片时就是资源管理器所在的那块屏幕）
pub fn at_cursor(monitors: &[MonitorHandle]) -> Option<MonitorHandle> {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut p = POINT::default();
        unsafe { GetCursorPos(&mut p) }.ok()?;
        return monitors
            .iter()
            .find(|m| {
                let (o, s) = (m.position(), m.size());
                p.x >= o.x && p.y >= o.y && p.x < o.x + s.width as i32 && p.y < o.y + s.height as i32
            })
            .cloned();
    }
    #[cfg(not(windows))]
    {
        let _ = monitors;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Rect = Rect::new(0, 0, 2560, 1392);
    const LEFT: Rect = Rect::new(-1920, 100, 1920, 1040);

    fn inside(r: Rect, a: Rect) -> bool {
        r.x >= a.x && r.y >= a.y && r.x + r.w as i32 <= a.x + a.w as i32 && r.y + r.h as i32 <= a.y + a.h as i32
    }

    #[test]
    fn image_window_keeps_aspect_and_stays_inside() {
        for a in [A, LEFT] {
            for img in [(12000, 8000), (3000, 4000), (1920, 1080), (800, 1200), (64, 64), (1000, 20000), (20000, 800), (1, 1)] {
                let r = fit_image(img, a, 1.0, 3.0);
                assert!(inside(r, a), "{img:?} {r:?}");
                assert!(r.w >= 520 && r.h >= 380, "{img:?} {r:?}");
            }
        }
        let r = fit_image((12000, 8000), A, 1.0, 3.0);
        assert!((r.w as f64 / r.h as f64 - 1.5).abs() < 0.01);
        // 放得下的图按原尺寸
        let r = fit_image((1920, 1080), A, 1.0, 3.0);
        assert_eq!((r.w, r.h), (1920, 1080));
    }

    #[test]
    fn small_image_respects_upscale_setting() {
        let r = fit_image((600, 400), A, 1.0, 1.0);
        assert_eq!((r.w, r.h), (600, 400));
        let r = fit_image((600, 400), A, 1.0, 3.0);
        assert!(r.w > 600 && r.h as f64 <= A.h as f64 * 0.46, "{r:?}");
    }

    #[test]
    fn restore_pulls_back_on_screen() {
        // 右下角伸出屏幕
        let r = restore(Rect::new(2400, 1300, 1300, 800), &[A, LEFT]).unwrap();
        assert!(inside(r, A), "{r:?}");
        assert_eq!((r.w, r.h), (1300, 800));
        // 主要在左屏
        let r = restore(Rect::new(-1500, -50, 1300, 800), &[A, LEFT]).unwrap();
        assert!(inside(r, LEFT), "{r:?}");
        // 显示器拔掉了 / 最小化时的 -32000
        assert_eq!(restore(Rect::new(-32000, -32000, 1300, 800), &[A]), None);
        // 比屏幕还大
        assert!(inside(restore(Rect::new(0, 0, 5000, 3000), &[A]).unwrap(), A));
        // 位置正常的不动
        let ok = Rect::new(300, 200, 1300, 800);
        assert_eq!(restore(ok, &[A, LEFT]), Some(ok));
    }
}
