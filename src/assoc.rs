//! 注册到 Windows“打开方式 / 默认应用”（只写当前用户 HKCU，不需要管理员权限，可随时撤销）。
//!
//! Windows 10/11 不允许程序自己抢默认程序，所以这里做的是“登记”：
//! 登记后 SwiftView 会出现在右键“打开方式”和 设置 → 默认应用 里，由用户自己点选。

#[cfg(windows)]
mod imp {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegDeleteTreeW,
        RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };
    use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
    use windows::core::{HSTRING, PCWSTR};

    const APP: &str = "SwiftView";
    const CAPS: &str = r"Software\SwiftView\Capabilities";

    struct Key(HKEY);
    impl Drop for Key {
        fn drop(&mut self) {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    fn create(path: &str) -> Result<Key, String> {
        let mut k = HKEY::default();
        let r = unsafe { RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, None, REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut k, None) };
        if r == ERROR_SUCCESS { Ok(Key(k)) } else { Err(crate::tf!("写注册表失败（{0}）：{1}", path, r.0)) }
    }

    fn set(k: &Key, name: &str, value: &str) -> Result<(), String> {
        let w: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = unsafe { std::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2) };
        let name = HSTRING::from(name);
        let r = unsafe { RegSetValueExW(k.0, if name.is_empty() { PCWSTR::null() } else { PCWSTR(name.as_ptr()) }, None, REG_SZ, Some(bytes)) };
        if r == ERROR_SUCCESS { Ok(()) } else { Err(crate::tf!("写注册表失败：{0}", r.0)) }
    }

    fn put(path: &str, name: &str, value: &str) -> Result<(), String> {
        set(&create(path)?, name, value)
    }

    fn exts() -> impl Iterator<Item = (&'static str, &'static str)> {
        crate::scan::IMAGE_EXTS.iter().map(|e| (*e, "SwiftView.Image")).chain(crate::video::VIDEO_EXTS.iter().map(|e| (*e, "SwiftView.Video")))
    }

    pub fn register() -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let exe = exe.display().to_string();
        let open = format!("\"{exe}\" \"%1\"");
        for (prog, name) in [("SwiftView.Image", crate::i18n::tr("SwiftView 图片")), ("SwiftView.Video", crate::i18n::tr("SwiftView 视频"))] {
            let base = format!(r"Software\Classes\{prog}");
            put(&base, "", name)?;
            put(&format!(r"{base}\DefaultIcon"), "", &format!("\"{exe}\",0"))?;
            put(&format!(r"{base}\shell\open\command"), "", &open)?;
        }
        // “打开方式”列表
        let app = format!(r"Software\Classes\Applications\{}", exe.rsplit(['\\', '/']).next().unwrap_or("SwiftView.exe"));
        put(&app, "FriendlyAppName", APP)?;
        put(&format!(r"{app}\shell\open\command"), "", &open)?;
        // 默认应用设置里的“SwiftView”条目
        put(CAPS, "ApplicationName", APP)?;
        put(CAPS, "ApplicationDescription", crate::i18n::tr("极速看图与视频浏览"))?;
        put(CAPS, "ApplicationIcon", &format!("\"{exe}\",0"))?;
        let fa = create(&format!(r"{CAPS}\FileAssociations"))?;
        let st = create(&format!(r"{app}\SupportedTypes"))?;
        for (e, prog) in exts() {
            set(&fa, &format!(".{e}"), prog)?;
            set(&st, &format!(".{e}"), "")?;
            put(&format!(r"Software\Classes\.{e}\OpenWithProgids"), prog, "")?;
        }
        put(r"Software\RegisteredApplications", APP, CAPS)?;
        notify();
        Ok(())
    }

    pub fn unregister() -> Result<(), String> {
        let exe_name = std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_else(|| "SwiftView.exe".into());
        unsafe {
            for k in ["Software\\Classes\\SwiftView.Image".to_string(), "Software\\Classes\\SwiftView.Video".to_string(), format!(r"Software\Classes\Applications\{exe_name}"), r"Software\SwiftView\Capabilities".to_string()] {
                let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(k));
            }
            for (e, prog) in exts() {
                let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(format!(r"Software\Classes\.{e}\OpenWithProgids")), &HSTRING::from(prog));
            }
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(r"Software\RegisteredApplications"), &HSTRING::from(APP));
        }
        notify();
        Ok(())
    }

    pub fn is_registered() -> bool {
        let mut k = HKEY::default();
        let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(r"Software\RegisteredApplications"), None, KEY_READ, &mut k) };
        if r != ERROR_SUCCESS {
            return false;
        }
        let k = Key(k);
        let r = unsafe { RegQueryValueExW(k.0, &HSTRING::from(APP), None, None, None, None) };
        r == ERROR_SUCCESS
    }

    fn notify() {
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    }

    pub fn open_settings() {
        // Win11 可直接跳到本程序的默认应用页；Win10 打开默认应用总页
        let _ = std::process::Command::new("explorer.exe").arg("ms-settings:defaultapps?registeredAppUser=SwiftView").spawn();
    }
}

pub fn register() -> Result<(), String> {
    #[cfg(windows)]
    {
        imp::register()
    }
    #[cfg(not(windows))]
    {
        Err(crate::i18n::tr("仅 Windows 可用").into())
    }
}

pub fn unregister() -> Result<(), String> {
    #[cfg(windows)]
    {
        imp::unregister()
    }
    #[cfg(not(windows))]
    {
        Err(crate::i18n::tr("仅 Windows 可用").into())
    }
}

pub fn is_registered() -> bool {
    #[cfg(windows)]
    {
        imp::is_registered()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn open_settings() {
    #[cfg(windows)]
    imp::open_settings();
}
