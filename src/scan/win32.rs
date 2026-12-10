//! Win32 FindFirstFileExW 极速枚举。

use super::{DirEntry, FileEntry, is_listed_ext};
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, FILETIME};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic,
    FindExSearchNameMatch, FindFirstFileExW, FindNextFileW, WIN32_FIND_DATAW,
};
use windows::core::PCWSTR;

#[inline]
fn ft(t: FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
}

pub fn enumerate(dir: &Path) -> std::io::Result<(Vec<FileEntry>, Vec<DirEntry>)> {
    // 超过 MAX_PATH 时加 \\?\ 前缀
    let mut pattern: Vec<u16> = Vec::with_capacity(300);
    let dir_w: Vec<u16> = dir.as_os_str().encode_wide().collect();
    let already_prefixed = dir_w.starts_with(&[b'\\' as u16, b'\\' as u16, b'?' as u16]);
    if dir_w.len() > 240 && !already_prefixed {
        pattern.extend("\\\\?\\".encode_utf16());
    }
    pattern.extend_from_slice(&dir_w);
    if !matches!(pattern.last(), Some(&c) if c == b'\\' as u16 || c == b'/' as u16) {
        pattern.push(b'\\' as u16);
    }
    pattern.push(b'*' as u16);
    pattern.push(0);

    let mut data = WIN32_FIND_DATAW::default();
    let handle = unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            &mut data as *mut _ as *mut core::ffi::c_void,
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    let handle = match handle {
        Ok(h) => h,
        Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => return Ok((Vec::new(), Vec::new())),
        Err(e) => return Err(std::io::Error::other(e.to_string())),
    };

    let mut out = Vec::with_capacity(4096);
    let mut dirs = Vec::new();
    loop {
        let attr = data.dwFileAttributes;
        if attr & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
            let len = data.cFileName.iter().position(|&c| c == 0).unwrap_or(data.cFileName.len());
            let wname = &data.cFileName[..len];
            let dot = b'.' as u16;
            let special = wname == [dot] || wname == [dot, dot];
            if !special && attr & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0) == 0 {
                let os = OsString::from_wide(wname);
                dirs.push(DirEntry { path: dir.join(&os), name: String::from_utf16_lossy(wname).into_boxed_str() });
            }
        } else {
            let len = data.cFileName.iter().position(|&c| c == 0).unwrap_or(data.cFileName.len());
            let wname = &data.cFileName[..len];
            // 先只看扩展名，避免为非图片文件分配字符串
            if let Some(dot) = wname.iter().rposition(|&c| c == b'.' as u16) {
                let ext = String::from_utf16_lossy(&wname[dot + 1..]);
                if is_listed_ext(&ext) {
                    let os = OsString::from_wide(wname);
                    out.push(FileEntry {
                        path: dir.join(&os),
                        name: String::from_utf16_lossy(wname).into_boxed_str(),
                        size: ((data.nFileSizeHigh as u64) << 32) | data.nFileSizeLow as u64,
                        created: ft(data.ftCreationTime),
                        modified: ft(data.ftLastWriteTime),
                    });
                }
            }
        }
        if let Err(e) = unsafe { FindNextFileW(handle, &mut data) } {
            unsafe {
                let _ = FindClose(handle);
            }
            if e.code() == ERROR_NO_MORE_FILES.to_hresult() {
                break;
            }
            return Err(std::io::Error::other(e.to_string()));
        }
    }
    Ok((out, dirs))
}
