//! 日志与崩溃报告：日志写到 exe 同目录的 SwiftView.log（不可写则写到临时目录），
//! panic 时记录完整信息并弹窗提示，避免"静默闪退"。

use std::io::Write;
use std::path::PathBuf;

pub fn log_path() -> PathBuf {
    let beside_exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("SwiftView.log")));
    if let Some(p) = beside_exe
        && std::fs::OpenOptions::new().create(true).append(true).open(&p).is_ok()
    {
        return p;
    }
    std::env::temp_dir().join("SwiftView.log")
}

pub fn init_logging() {
    let path = log_path();
    // 每次启动覆盖，只保留本次运行
    let file = std::fs::File::create(&path).ok();
    let mut b = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("swiftview=info,wgpu_core=warn,wgpu_hal=warn"),
    );
    if let Some(f) = file {
        b.target(env_logger::Target::Pipe(Box::new(f)));
    }
    b.init();

    std::panic::set_hook(Box::new(move |info| {
        let bt = std::backtrace::Backtrace::force_capture();
        let msg = crate::tf!("SwiftView 崩溃：{0}\n\n{1}", info, bt);
        log::error!("{msg}");
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&path) {
            let _ = writeln!(f, "{msg}");
        }
        fatal(&crate::tf!("{0}\n\n详细日志：{1}", info, path.display()));
    }));
}

/// 弹出错误框（仅 Windows），其他平台只写 stderr。
pub fn fatal(text: &str) {
    eprintln!("{text}");
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        use windows::core::PCWSTR;
        let t: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
        let c: Vec<u16> = "SwiftView".encode_utf16().chain(Some(0)).collect();
        MessageBoxW(None, PCWSTR(t.as_ptr()), PCWSTR(c.as_ptr()), MB_OK | MB_ICONERROR);
    }
}
