//! 视图数学：适应窗口 / 以指针为锚点缩放 / 平移约束 / 长按 1:1 映射。全部使用物理像素。

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct V2 {
    pub x: f32,
    pub y: f32,
}

impl V2 {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Fit,
    Manual,
}

pub const MIN_SCALE: f32 = 0.01;
pub const MAX_SCALE: f32 = 64.0;

#[derive(Clone, Copy, Debug)]
pub struct View {
    pub scale: f32,
    /// 图片左上角在窗口中的位置
    pub origin: V2,
    pub mode: Mode,
}

impl Default for View {
    fn default() -> Self {
        Self { scale: 1.0, origin: V2::new(0.0, 0.0), mode: Mode::Fit }
    }
}

/// 进行中的平滑缩放动画（对数空间插值，锚点保持不动）。
#[derive(Clone, Copy, Debug)]
pub struct ZoomAnim {
    pub anchor: V2,
    pub target: f32,
}

/// 适应窗口时小图最多放大几倍（f32 位存储；1.0 = 不放大，0 = 不限）。由设置写入。
static UPSCALE_MAX: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3F80_0000);

pub fn set_upscale_max(v: f32) {
    UPSCALE_MAX.store(v.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

pub fn upscale_max() -> f32 {
    let v = f32::from_bits(UPSCALE_MAX.load(std::sync::atomic::Ordering::Relaxed));
    if v <= 0.0 { MAX_SCALE } else { v.max(1.0) }
}

pub fn fit_scale(img: V2, win: V2) -> f32 {
    if img.x <= 0.0 || img.y <= 0.0 {
        return 1.0;
    }
    // 大图缩小到完整可见；小图按设置放大到适应窗口（有倍数上限，避免放得太糊）
    (win.x / img.x).min(win.y / img.y).min(upscale_max())
}

impl View {
    pub fn origin_arr(&self) -> [f32; 2] {
        [self.origin.x, self.origin.y]
    }

    pub fn fit(img: V2, win: V2) -> Self {
        let s = fit_scale(img, win);
        let mut v = Self { scale: s, origin: V2::new(0.0, 0.0), mode: Mode::Fit };
        v.clamp(img, win);
        v
    }

    pub fn actual_size(img: V2, win: V2, anchor: V2, from: &View) -> Self {
        let mut v = *from;
        v.zoom_at(anchor, 1.0, img, win);
        v
    }

    /// 以 `anchor`（窗口坐标）为中心缩放到 `new_scale`。
    pub fn zoom_at(&mut self, anchor: V2, new_scale: f32, img: V2, win: V2) {
        let ns = new_scale.clamp(MIN_SCALE, MAX_SCALE);
        let ix = (anchor.x - self.origin.x) / self.scale;
        let iy = (anchor.y - self.origin.y) / self.scale;
        self.scale = ns;
        self.origin = V2::new(anchor.x - ix * ns, anchor.y - iy * ns);
        self.mode = Mode::Manual;
        self.clamp(img, win);
    }

    pub fn pan(&mut self, dx: f32, dy: f32, img: V2, win: V2) {
        self.origin.x += dx;
        self.origin.y += dy;
        self.clamp(img, win);
    }

    /// 小于窗口的维度居中；大于窗口的维度不允许露出空白。
    pub fn clamp(&mut self, img: V2, win: V2) {
        let w = img.x * self.scale;
        let h = img.y * self.scale;
        self.origin.x = if w <= win.x { (win.x - w) / 2.0 } else { self.origin.x.clamp(win.x - w, 0.0) };
        self.origin.y = if h <= win.y { (win.y - h) / 2.0 } else { self.origin.y.clamp(win.y - h, 0.0) };
    }

    pub fn exceeds(&self, img: V2, win: V2) -> bool {
        img.x * self.scale > win.x + 0.5 || img.y * self.scale > win.y + 0.5
    }

    pub fn contains(&self, p: V2, img: V2) -> bool {
        p.x >= self.origin.x
            && p.y >= self.origin.y
            && p.x <= self.origin.x + img.x * self.scale
            && p.y <= self.origin.y + img.y * self.scale
    }

    /// 动画步进；返回 true 表示仍在进行。
    pub fn step_anim(&mut self, anim: &ZoomAnim, img: V2, win: V2) -> bool {
        let ratio = anim.target / self.scale;
        if (ratio.ln()).abs() < 0.003 {
            self.zoom_at(anim.anchor, anim.target, img, win);
            return false;
        }
        let next = self.scale * ratio.powf(0.38);
        self.zoom_at(anim.anchor, next, img, win);
        true
    }
}

/// 左键长按放大（FastStone 手感）：
/// 把"适应窗口视图里光标指着的那个像素"放到光标下，
/// 因此在按住时把鼠标从窗口左上划到右下 = 浏览整张原图。
pub fn hold_view(fit: &View, cursor: V2, hold_scale: f32, img: V2, win: V2) -> View {
    let ix = ((cursor.x - fit.origin.x) / fit.scale).clamp(0.0, img.x);
    let iy = ((cursor.y - fit.origin.y) / fit.scale).clamp(0.0, img.y);
    let mut v = View { scale: hold_scale, origin: V2::new(cursor.x - ix * hold_scale, cursor.y - iy * hold_scale), mode: Mode::Manual };
    v.clamp(img, win);
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zoom_keeps_anchor() {
        let img = V2::new(4000.0, 3000.0);
        let win = V2::new(1000.0, 800.0);
        let mut v = View::fit(img, win);
        let a = V2::new(600.0, 300.0);
        let ix = (a.x - v.origin.x) / v.scale;
        v.zoom_at(a, 1.0, img, win);
        assert!(((a.x - v.origin.x) / v.scale - ix).abs() < 1e-2);
    }
    #[test]
    fn fit_small_image_not_upscaled() {
        let v = View::fit(V2::new(100.0, 50.0), V2::new(1000.0, 800.0));
        assert_eq!(v.scale, 1.0);
        assert_eq!(v.origin, V2::new(450.0, 375.0));
    }
}
