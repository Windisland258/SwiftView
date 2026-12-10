//! ICC 配置文件名称解析（'desc' 标签，支持 v2 'desc' 与 v4 'mluc'）。

pub fn description(icc: &[u8]) -> Option<String> {
    if icc.len() < 132 {
        return None;
    }
    let be32 = |o: usize| -> Option<u32> { icc.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])) };
    let count = be32(128)? as usize;
    for i in 0..count.min(256) {
        let e = 132 + i * 12;
        if icc.get(e..e + 4)? != b"desc" {
            continue;
        }
        let off = be32(e + 4)? as usize;
        let len = be32(e + 8)? as usize;
        let tag = icc.get(off..off.checked_add(len)?)?;
        return match tag.get(0..4)? {
            b"desc" => {
                let n = u32::from_be_bytes(tag.get(8..12)?.try_into().ok()?) as usize;
                let s = tag.get(12..12 + n)?;
                Some(String::from_utf8_lossy(s).trim_end_matches('\0').trim().to_string())
            }
            b"mluc" => {
                let rec_size = u32::from_be_bytes(tag.get(12..16)?.try_into().ok()?) as usize;
                if rec_size < 12 {
                    return None;
                }
                let slen = u32::from_be_bytes(tag.get(20..24)?.try_into().ok()?) as usize;
                let soff = u32::from_be_bytes(tag.get(24..28)?.try_into().ok()?) as usize;
                let s = tag.get(soff..soff + slen)?;
                let u: Vec<u16> = s.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                Some(String::from_utf16_lossy(&u).trim_end_matches('\0').trim().to_string())
            }
            _ => None,
        }
        .filter(|s| !s.is_empty());
    }
    None
}
