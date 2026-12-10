fn main() {
    // 仅在目标为 Windows 时把图标嵌入 exe（MSVC 用 rc.exe，GNU 用 windres）
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/swiftview.rc", embed_resource::NONE).manifest_optional().unwrap();
    }
    println!("cargo:rerun-if-changed=assets/swiftview.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
}
