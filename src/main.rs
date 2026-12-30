//! SwiftView — 极速无边框看图软件（Windows 10/11 原生）
//!
//! 冷启动顺序（双击图片打开时）：
//!   1. 后台开始准备 GPU → 2. 立即把目标图投递到解码线程（最高优先级），并读文件头拿尺寸
//!   3. 主线程按图片尺寸建窗口，接上 GPU → 4. 解码完成即上传并呈现首帧（不等目录扫描）
//!   界面线程全程不碰图片所在的盘：机械硬盘休眠时，窗口也要马上出来。

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
// 渲染 / 截图函数参数多是有意的（避免为一次调用再包一层结构体）
#![allow(clippy::too_many_arguments, clippy::type_complexity)]

mod app;
mod color;
mod config;
mod crash;
mod drawer;
mod meta;
mod ops;
mod probe;
mod decode;
mod fonts;
mod gpu;
mod hud;
mod loader;
mod scan;
mod store;
mod thumbs;
mod browser;
mod clip;
mod menu;
mod settings;
mod shot;
mod shell;
mod assoc;
mod compare;
mod theme;
mod util;
mod keymap;
mod marks;
mod history;
mod drive;
#[macro_use]
mod i18n;
mod help;
mod video;
mod videobar;
mod view;
mod winpos;
mod navui;

use app::{App, UserEvent};
use egui_winit::winit::event_loop::EventLoop;
use parking_lot::Mutex;
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let started = Instant::now();
    crash::init_logging();
    log::info!("SwiftView {} 启动，参数：{:?}", env!("CARGO_PKG_VERSION"), std::env::args_os().collect::<Vec<_>>());

    let early_gpu = gpu::spawn_early();
    shell::init();
    let arg: Option<PathBuf> = std::env::args_os().nth(1).map(PathBuf::from);

    let event_loop = EventLoop::<UserEvent>::with_user_event().build().expect("event loop");
    let proxy = Mutex::new(event_loop.create_proxy());
    let waker = util::Waker::new(move || {
        let _ = proxy.lock().send_event(UserEvent::Wake);
    });

    let cfg = config::Config::load();
    i18n::set(i18n::Lang::resolve(&cfg.lang));
    view::set_upscale_max(cfg.upscale_max);
    let color = color::ColorCtx::new(cfg.color_management);
    // 先装好显示器的色彩配置再解码，免得首图解完又重来一遍
    let color_early = color.clone();
    std::thread::spawn(move || {
        if let Some(icc) = color::primary_monitor_icc() {
            color_early.set_display(Some(icc));
        }
    });
    let budget = (cfg.cache_budget_mb.clamp(256, 1 << 20) as usize) << 20;
    let loader = loader::Loader::new(waker.clone(), budget, color.clone());
    let mut app = App::new(waker, loader, color, cfg, started, early_gpu);
    // 隐私：无参数启动时不恢复任何上次的图片 / 目录
    if let Some(p) = arg {
        app.open_arg(p);
    }
    if let Err(e) = event_loop.run_app(&mut app) {
        log::error!("event loop: {e}");
    }
}

#[cfg(test)]
mod bench {
    //! 手动性能基准：
    //! SWIFTVIEW_BENCH_FILE=大图 SWIFTVIEW_BENCH_DIR=万图目录 cargo test --release bench -- --ignored --nocapture
    use std::time::Instant;

    #[test]
    #[ignore]
    fn bench_decode_and_scan() {
        let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Info).try_init();
        if let Ok(files) = std::env::var("SWIFTVIEW_BENCH_FILE") {
            for f in files.split(';') {
                let t = Instant::now();
                let img = crate::decode::decode_file(f.as_ref(), &crate::color::ColorCtx::new(false)).expect("decode");
                println!(
                    "decode {f}: {}x{} {} -> {:.0} ms (预览层 {:?})",
                    img.width(),
                    img.height(),
                    img.format,
                    t.elapsed().as_secs_f64() * 1000.0,
                    img.preview.as_ref().map(|p| (p.width, p.height))
                );
            }
        }
        if let Ok(dir) = std::env::var("SWIFTVIEW_BENCH_DIR") {
            for _ in 0..3 {
                let t = Instant::now();
                let mut v = crate::scan::enumerate_dir(dir.as_ref()).unwrap().0;
                let e = t.elapsed();
                let t = Instant::now();
                crate::scan::sort_entries(&mut v, crate::scan::SortSpec { key: crate::scan::SortKey::Name, ascending: true });
                println!("scan {} files: enum {:?}, sort(name) {:?}", v.len(), e, t.elapsed());
            }
        }
    }
}

#[cfg(test)]
mod formats {
    #[test]
    #[ignore]
    fn decode_all_in_dir() {
        let dir = std::env::var("SWIFTVIEW_FMT_DIR").unwrap();
        let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
        names.sort();
        let color = crate::color::ColorCtx::new(true);
        for p in names {
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::decode::decode_file(&p, &color))) {
                Ok(Ok(i)) => println!(
                    "OK   {name:<14} {}x{} {} frames={} icc={} cm={}",
                    i.width(),
                    i.height(),
                    i.format,
                    i.anim.as_ref().map_or(1, |a| a.len()),
                    i.icc.is_some(),
                    i.color_managed
                ),
                Ok(Err(e)) => println!("ERR  {name:<14} {e}"),
                Err(_) => println!("PANIC {name}"),
            }
            if std::panic::catch_unwind(|| crate::meta::read(&p, None)).is_err() {
                println!("META PANIC {name}");
            }
        }
    }
}
