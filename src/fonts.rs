//! 中日文字体：运行时从系统字体目录加载（不打包进 exe，保持单文件体积）。
//! 日文界面优先用日文字体（汉字字形符合日本习惯），再用中文字体兜底文件名里的简体字。

use crossbeam_channel::{Receiver, bounded};

/// 后台读取字体文件：按优先级返回（第一个是主字体，其余兜底）
pub fn load_async() -> Receiver<Vec<Vec<u8>>> {
    let (tx, rx) = bounded(1);
    let lang = crate::i18n::lang();
    std::thread::Builder::new()
        .name("font-load".into())
        .spawn(move || {
            let mut out = Vec::new();
            for group in candidates(lang) {
                if let Some((p, bytes)) = group.iter().find_map(|p| std::fs::read(p).ok().map(|b| (p.clone(), b))) {
                    log::info!("CJK font: {p}");
                    out.push(bytes);
                }
            }
            if out.is_empty() {
                log::warn!("未找到中文字体，文件名中的中文可能显示为方块");
            }
            let _ = tx.send(out);
        })
        .ok();
    rx
}

/// 每组取第一个存在的文件
pub fn candidates(lang: crate::i18n::Lang) -> Vec<Vec<String>> {
    let zh: &[&str];
    let ja: &[&str];
    let root: String;
    if cfg!(windows) {
        root = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()) + "\\Fonts\\";
        zh = &["msyh.ttc", "msyh.ttf", "simhei.ttf", "simsun.ttc"];
        ja = &["YuGothM.ttc", "YuGothR.ttc", "meiryo.ttc", "msgothic.ttc"];
    } else {
        root = String::new();
        zh = &[
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
        ];
        ja = &[];
    }
    let g = |l: &[&str]| l.iter().map(|f| format!("{root}{f}")).collect::<Vec<_>>();
    if lang == crate::i18n::Lang::Ja && !ja.is_empty() { vec![g(ja), g(zh)] } else { vec![g(zh)] }
}

pub fn install(ctx: &egui::Context, fonts: Vec<Vec<u8>>) {
    if fonts.is_empty() {
        return;
    }
    let mut defs = egui::FontDefinitions::default();
    // 比例字体：系统中日文字体优先（与系统 UI 一致），默认字体兜底符号；等宽字体只把中日文作为后备
    for (i, bytes) in fonts.into_iter().enumerate() {
        let name = format!("cjk{i}");
        defs.font_data.insert(name.clone(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        defs.families.entry(egui::FontFamily::Proportional).or_default().insert(i, name.clone());
        defs.families.entry(egui::FontFamily::Monospace).or_default().push(name);
    }
    ctx.set_fonts(defs);
}
