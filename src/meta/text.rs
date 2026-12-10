//! 文本块读取：PNG tEXt / zTXt / iTXt（逐块 seek，跳过 IDAT，不读整张大图），JPEG COM。

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const MAX_TEXT: usize = 32 << 20;

pub fn read_text_chunks(path: &Path) -> Vec<(String, String)> {
    let Ok(f) = File::open(path) else { return vec![] };
    let mut r = BufReader::new(f);
    let mut sig = [0u8; 8];
    if r.read_exact(&mut sig).is_err() {
        return vec![];
    }
    if &sig == b"\x89PNG\r\n\x1a\n" {
        png_chunks(&mut r).unwrap_or_default()
    } else if sig[..2] == [0xFF, 0xD8] {
        let _ = r.seek(SeekFrom::Start(2));
        jpeg_comments(&mut r).unwrap_or_default()
    } else {
        vec![]
    }
}

fn png_chunks(r: &mut BufReader<File>) -> std::io::Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    loop {
        let mut hdr = [0u8; 8];
        if r.read_exact(&mut hdr).is_err() {
            break;
        }
        let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
        let ty = &hdr[4..8];
        match ty {
            b"tEXt" | b"zTXt" | b"iTXt" if len <= MAX_TEXT => {
                let mut data = vec![0u8; len];
                r.read_exact(&mut data)?;
                r.seek_relative(4)?;
                if let Some(kv) = parse_text(ty, &data) {
                    out.push(kv);
                }
            }
            b"IEND" => break,
            _ => r.seek_relative(len as i64 + 4)?,
        }
    }
    Ok(out)
}

fn parse_text(ty: &[u8], d: &[u8]) -> Option<(String, String)> {
    let nul = d.iter().position(|&b| b == 0)?;
    let key = latin1(&d[..nul]);
    let rest = &d[nul + 1..];
    let val = match ty {
        b"tEXt" => latin1(rest),
        b"zTXt" => latin1(&inflate(rest.get(1..)?)?),
        b"iTXt" => {
            let compressed = *rest.first()? == 1;
            let rest = rest.get(2..)?;
            let l1 = rest.iter().position(|&b| b == 0)?;
            let rest = &rest[l1 + 1..];
            let l2 = rest.iter().position(|&b| b == 0)?;
            let text = &rest[l2 + 1..];
            if compressed {
                String::from_utf8_lossy(&inflate(text)?).to_string()
            } else {
                String::from_utf8_lossy(text).to_string()
            }
        }
        _ => return None,
    };
    Some((key, val))
}

fn latin1(b: &[u8]) -> String {
    // 很多工具实际写的是 UTF-8，优先按 UTF-8 解读
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => b.iter().map(|&c| c as char).collect(),
    }
}

fn inflate(b: &[u8]) -> Option<Vec<u8>> {
    miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(b, MAX_TEXT).ok()
}

fn jpeg_comments(r: &mut BufReader<File>) -> std::io::Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    loop {
        let mut m = [0u8; 2];
        r.read_exact(&mut m)?;
        if m[0] != 0xFF {
            break;
        }
        if m[1] == 0xD9 || m[1] == 0xDA {
            break; // EOI / SOS：之后是图像数据
        }
        let mut l = [0u8; 2];
        r.read_exact(&mut l)?;
        let len = u16::from_be_bytes(l) as usize;
        if len < 2 {
            break;
        }
        if m[1] == 0xFE {
            let mut d = vec![0u8; len - 2];
            r.read_exact(&mut d)?;
            let s = String::from_utf8_lossy(&d).trim_end_matches('\0').to_string();
            if !s.trim().is_empty() {
                out.push(("Comment".into(), s));
            }
        } else {
            r.seek_relative(len as i64 - 2)?;
        }
    }
    Ok(out)
}
