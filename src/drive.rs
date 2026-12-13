//! 判断文件所在的盘是不是机械硬盘（有寻道开销）。结果按盘符缓存，每个盘只查一次。
//! 机械硬盘上：缩略图优先用资源管理器已有的缓存（不读原图），整图读取并发更低（来回寻道反而更慢）。

use std::collections::HashMap;
use std::path::{Component, Path, Prefix};
use std::sync::{Mutex, OnceLock};

fn cache() -> &'static Mutex<HashMap<String, bool>> {
    static C: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 盘的标识：盘符（"E"）或网络路径（"\\server"），拿不到时为空
fn drive_key(path: &Path) -> String {
    match path.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(d) | Prefix::VerbatimDisk(d) => (d as char).to_ascii_uppercase().to_string(),
            Prefix::UNC(s, _) | Prefix::VerbatimUNC(s, _) => format!("\\\\{}", s.to_string_lossy()),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

/// 慢盘：机械硬盘或网络位置
pub fn is_slow(path: &Path) -> bool {
    let key = drive_key(path);
    if let Some(v) = cache().lock().ok().and_then(|c| c.get(&key).copied()) {
        return v;
    }
    let v = query(&key);
    if let Ok(mut c) = cache().lock() {
        c.insert(key.clone(), v);
    }
    if v {
        log::info!("{key} 是机械硬盘 / 网络位置：缩略图优先用系统缓存，读盘降低并发");
    }
    v
}

#[cfg(windows)]
fn query(key: &str) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows::Win32::System::IO::DeviceIoControl;
    use windows::Win32::System::Ioctl::{
        DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_PROPERTY_QUERY, StorageDeviceSeekPenaltyProperty,
    };
    use windows::core::PCWSTR;
    if key.starts_with("\\\\") {
        return true; // 网络位置
    }
    if key.len() != 1 {
        return false;
    }
    let name: Vec<u16> = format!("\\\\.\\{key}:").encode_utf16().chain(Some(0)).collect();
    unsafe {
        // 访问权限给 0：只查属性，不需要管理员
        let Ok(h) = CreateFileW(PCWSTR(name.as_ptr()), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) else {
            return false;
        };
        let q = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceSeekPenaltyProperty, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
        let mut d = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
        let mut ret = 0u32;
        let ok = DeviceIoControl(
            h,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&q as *const _ as *const _),
            std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(&mut d as *mut _ as *mut _),
            std::mem::size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
            Some(&mut ret),
            None,
        )
        .is_ok();
        let _ = CloseHandle(h);
        ok && d.IncursSeekPenalty
    }
}

#[cfg(not(windows))]
fn query(_key: &str) -> bool {
    // Linux 上测试用：SV_FAKE_HDD=1 时按机械硬盘处理
    std::env::var_os("SV_FAKE_HDD").is_some()
}

#[cfg(test)]
mod tests {
    #[test]
    fn keys() {
        assert_eq!(super::drive_key(std::path::Path::new("/tmp/x")), "");
    }
}
