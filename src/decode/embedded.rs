//! 从 JPEG 文件头里找内嵌预览，避免为缩略图读完几十 MB 的整张图：
//! - MPF（APP2 "MPF\0"）：很多相机 / 软件在文件末尾附带一张 1~2K 的大预览，按偏移只读那一段；
//! - EXIF IFD1 缩略图（APP1 "Exif\0\0"）：通常 160×120，就在文件头里，读 256KB 就能拿到。

#[derive(Default, Debug)]
pub struct Embedded {
    /// EXIF 方向（主图）
    pub orientation: u8,
    /// EXIF 小缩略图（JPEG 字节）
    pub exif_thumb: Option<Vec<u8>>,
    /// MPF 预览：(文件内绝对偏移, 字节数)
    pub mpf_preview: Option<(u64, u32)>,
}

struct Tiff<'a> {
    d: &'a [u8],
    le: bool,
}

impl<'a> Tiff<'a> {
    fn new(d: &'a [u8]) -> Option<Self> {
        let le = match d.get(..2)? {
            b"II" => true,
            b"MM" => false,
            _ => return None,
        };
        Some(Self { d, le })
    }
    fn u16(&self, o: usize) -> Option<u16> {
        let b = self.d.get(o..o + 2)?;
        Some(if self.le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) })
    }
    fn u32(&self, o: usize) -> Option<u32> {
        let b = self.d.get(o..o + 4)?;
        let a = [b[0], b[1], b[2], b[3]];
        Some(if self.le { u32::from_le_bytes(a) } else { u32::from_be_bytes(a) })
    }
    /// 遍历一个 IFD：返回 (tag, type, count, 值/偏移字段位置) 列表与下一个 IFD 偏移
    fn ifd(&self, off: usize) -> Option<(Vec<(u16, u16, u32, usize)>, u32)> {
        let n = self.u16(off)? as usize;
        if n > 512 {
            return None;
        }
        let mut v = Vec::with_capacity(n);
        for i in 0..n {
            let e = off + 2 + i * 12;
            v.push((self.u16(e)?, self.u16(e + 2)?, self.u32(e + 4)?, e + 8));
        }
        let next = self.u32(off + 2 + n * 12).unwrap_or(0);
        Some((v, next))
    }
    fn value_u32(&self, typ: u16, pos: usize) -> Option<u32> {
        match typ {
            3 => self.u16(pos).map(u32::from),
            4 => self.u32(pos),
            _ => None,
        }
    }
}

fn parse_exif(e: &[u8], out: &mut Embedded) {
    let Some(t) = Tiff::new(e) else { return };
    let Some(ifd0) = t.u32(4) else { return };
    let Some((entries, next)) = t.ifd(ifd0 as usize) else { return };
    for (tag, typ, _, pos) in &entries {
        if *tag == 0x0112 {
            out.orientation = t.value_u32(*typ, *pos).unwrap_or(1).clamp(1, 8) as u8;
        }
    }
    if next == 0 {
        return;
    }
    let Some((ifd1, _)) = t.ifd(next as usize) else { return };
    let get = |want: u16| ifd1.iter().find(|x| x.0 == want).and_then(|&(_, typ, _, pos)| t.value_u32(typ, pos));
    if let (Some(off), Some(len)) = (get(0x0201), get(0x0202)) {
        let (off, len) = (off as usize, len as usize);
        if len > 100 && off + len <= e.len() && e[off..].starts_with(&[0xFF, 0xD8]) {
            out.exif_thumb = Some(e[off..off + len].to_vec());
        }
    }
}

/// `mpf_base`：MPF 段里 TIFF 头在文件中的绝对位置
fn parse_mpf(m: &[u8], mpf_base: u64, out: &mut Embedded) {
    let Some(t) = Tiff::new(m) else { return };
    let Some(ifd0) = t.u32(4) else { return };
    let Some((entries, _)) = t.ifd(ifd0 as usize) else { return };
    let Some(&(_, _, count, pos)) = entries.iter().find(|x| x.0 == 0xB002) else { return };
    let Some(off) = t.u32(pos) else { return };
    let n = (count / 16) as usize;
    let mut best: Option<(u64, u32)> = None;
    for i in 1..n.min(16) {
        let e = off as usize + i * 16;
        let (Some(size), Some(rel)) = (t.u32(e + 4), t.u32(e + 8)) else { continue };
        // 只要 64KB ~ 8MB 的预览：太小不清楚，太大就失去意义
        if rel == 0 || !(64 * 1024..=8 * 1024 * 1024).contains(&size) {
            continue;
        }
        if best.is_none_or(|b| size > b.1) {
            best = Some((mpf_base + rel as u64, size));
        }
    }
    out.mpf_preview = best;
}

/// 解析文件开头（建议 256KB）中的 APP1 / APP2 段
pub fn scan(head: &[u8]) -> Embedded {
    let mut out = Embedded { orientation: 1, ..Default::default() };
    if !head.starts_with(&[0xFF, 0xD8]) {
        return out;
    }
    let mut p = 2usize;
    while p + 4 <= head.len() {
        if head[p] != 0xFF {
            break;
        }
        let marker = head[p + 1];
        if marker == 0xFF {
            p += 1;
            continue;
        }
        if marker == 0xDA || marker == 0xD9 {
            break; // 图像数据开始
        }
        let len = u16::from_be_bytes([head[p + 2], head[p + 3]]) as usize;
        let start = p + 4;
        let end = p + 2 + len;
        if len < 2 || end > head.len() {
            break;
        }
        let seg = &head[start..end];
        if marker == 0xE1 && seg.starts_with(b"Exif\0\0") {
            parse_exif(&seg[6..], &mut out);
        } else if marker == 0xE2 && seg.starts_with(b"MPF\0") {
            parse_mpf(&seg[4..], (start + 4) as u64, &mut out);
        }
        p = end;
    }
    out
}
