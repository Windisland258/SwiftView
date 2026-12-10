//! 中文字体：运行时从系统字体目录加载（不打包进 exe，保持单文件体积）。

use crossbeam_channel::{Receiver, bounded};

pub fn load_async() -> Receiver<Vec<u8>> {
    let (tx, rx) = bounded(1);
    std::thread::Builder::new()
        .name("font-load".into())
        .spawn(move || {
            for p in candidates() {
                if let Ok(bytes) = std::fs::read(&p) {
                    log::info!("CJK font: {p}");
                    let _ = tx.send(bytes);
                    return;
                }
            }
            log::warn!("未找到中文字体，文件名中的中文可能显示为方块");
        })
        .ok();
    rx
}

pub fn candidates() -> Vec<String> {
    if cfg!(windows) {
        let root = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        ["msyh.ttc", "msyh.ttf", "simhei.ttf", "simsun.ttc"]
            .iter()
            .map(|f| format!("{root}\\Fonts\\{f}"))
            .collect()
    } else {
        [
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }
}

pub fn install(ctx: &egui::Context, bytes: Vec<u8>) {
    let mut defs = egui::FontDefinitions::default();
    defs.font_data.insert("cjk".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
    // 比例字体：微软雅黑优先（与系统 UI 一致），默认字体兜底符号；等宽字体只把中文作为后备
    defs.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "cjk".into());
    defs.families.entry(egui::FontFamily::Monospace).or_default().push("cjk".into());
    ctx.set_fonts(defs);
}
