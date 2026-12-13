//! 界面语言：中文（源文本）/ 日本語 / English。
//!
//! 代码里的界面文字一律写中文，显示前经过 `tr` 查表；带参数的用 `tf!`（占位符 `{0}` `{1:.1}`，
//! 译文可以调整顺序）。译文表在 `i18n/strings.tsv`：每行 `中文<TAB>日本語<TAB>English`，
//! 文字里的换行写作 `\n`。查不到的保持中文，不会出错。

use std::collections::HashMap;
use std::fmt::{Display, Write};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Zh = 0,
    Ja = 1,
    En = 2,
}

impl Lang {
    pub const ALL: [Lang; 3] = [Lang::Zh, Lang::Ja, Lang::En];

    pub fn code(self) -> &'static str {
        match self {
            Lang::Zh => "zh",
            Lang::Ja => "ja",
            Lang::En => "en",
        }
    }

    /// 语言自己的名字（选择器里显示，不随界面语言变）
    pub fn native(self) -> &'static str {
        match self {
            Lang::Zh => "中文",
            Lang::Ja => "日本語",
            Lang::En => "English",
        }
    }

    pub fn from_code(s: &str) -> Option<Lang> {
        match s.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "cn" => Some(Lang::Zh),
            "ja" | "jp" => Some(Lang::Ja),
            "en" => Some(Lang::En),
            _ => None,
        }
    }

    /// 配置为空时按系统界面语言决定
    pub fn resolve(cfg: &str) -> Lang {
        Lang::from_code(cfg).unwrap_or_else(system)
    }
}

static CUR: AtomicU8 = AtomicU8::new(0);

pub fn set(l: Lang) {
    CUR.store(l as u8, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    match CUR.load(Ordering::Relaxed) {
        1 => Lang::Ja,
        2 => Lang::En,
        _ => Lang::Zh,
    }
}

/// 系统界面语言
pub fn system() -> Lang {
    #[cfg(windows)]
    {
        // LANGID 低 10 位是主语言：0x04 中文、0x11 日语
        let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3ff;
        match id {
            0x04 => Lang::Zh,
            0x11 => Lang::Ja,
            _ => Lang::En,
        }
    }
    #[cfg(not(windows))]
    {
        let v = std::env::var("LANG").unwrap_or_default();
        if v.starts_with("ja") {
            Lang::Ja
        } else if v.starts_with("zh") || v.is_empty() || v.starts_with("C") {
            Lang::Zh
        } else {
            Lang::En
        }
    }
}

type Table = HashMap<&'static str, [&'static str; 2]>;

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        let mut m = HashMap::new();
        // 第一行是表头
        for line in include_str!("i18n/strings.tsv").lines().skip(1) {
            if line.is_empty() {
                continue;
            }
            let mut it = line.split('\t');
            let (Some(zh), Some(ja), Some(en)) = (it.next(), it.next(), it.next()) else { continue };
            m.insert(unescape(zh), [unescape(ja), unescape(en)]);
        }
        m
    })
}

/// 表里的 `\n` 换成真正的换行（只在含转义的条目上分配一次，之后一直复用）
fn unescape(s: &'static str) -> &'static str {
    if s.contains("\\n") { Box::leak(s.replace("\\n", "\n").into_boxed_str()) } else { s }
}

/// 翻译一段界面文字。中文或查不到时原样返回。
/// 同一个中文词在不同地方意思不同时，用 `词§场景` 区分（中文显示时去掉 `§` 及后面的部分）。
pub fn tr(s: &str) -> &str {
    let base = || s.split_once('§').map_or(s, |(a, _)| a);
    let i = match lang() {
        Lang::Zh => return base(),
        Lang::Ja => 0,
        Lang::En => 1,
    };
    match table().get(s) {
        Some(v) if !v[i].is_empty() => v[i],
        _ => base(),
    }
}

/// 按位置填参数：`{0}` `{1}`，可带格式 `{0:.1}` `{1:>3}`；`{{` `}}` 是花括号本身。
pub fn fill(tpl: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(tpl.len() + 16);
    let b = tpl.as_bytes();
    let mut i = 0;
    let mut next = 0;
    while i < b.len() {
        match b[i] {
            b'{' if b.get(i + 1) == Some(&b'{') => {
                out.push('{');
                i += 2;
            }
            b'}' if b.get(i + 1) == Some(&b'}') => {
                out.push('}');
                i += 2;
            }
            b'{' => {
                let Some(end) = tpl[i..].find('}') else {
                    out.push_str(&tpl[i..]);
                    break;
                };
                let spec = &tpl[i + 1..i + end];
                let (idx, fmt) = spec.split_once(':').unwrap_or((spec, ""));
                let k = idx.parse::<usize>().unwrap_or_else(|_| {
                    next += 1;
                    next - 1
                });
                if let Some(a) = args.get(k) {
                    put(&mut out, *a, fmt);
                }
                i += end + 1;
            }
            _ => {
                let ch = tpl[i..].chars().next().unwrap_or(' ');
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    out
}

fn put(out: &mut String, a: &dyn Display, fmt: &str) {
    // 支持 [>|<|^][宽度][.精度]
    let (align, rest) = match fmt.chars().next() {
        Some(c @ ('>' | '<' | '^')) => (Some(c), &fmt[1..]),
        _ => (None, fmt),
    };
    let (w, p) = rest.split_once('.').map_or((rest, None), |(w, p)| (w, p.parse::<usize>().ok()));
    let w = w.parse::<usize>().unwrap_or(0);
    let _ = match (align, p) {
        (Some('<'), Some(p)) => write!(out, "{a:<w$.p$}"),
        (Some('^'), Some(p)) => write!(out, "{a:^w$.p$}"),
        (_, Some(p)) => write!(out, "{a:>w$.p$}"),
        (Some('<'), None) => write!(out, "{a:<w$}"),
        (Some('^'), None) => write!(out, "{a:^w$}"),
        (Some(_), None) => write!(out, "{a:>w$}"),
        (None, None) if w > 0 => write!(out, "{a:w$}"),
        (None, None) => write!(out, "{a}"),
    };
}

/// 翻译并填参数：`tf!("共 {0} 张", n)`
#[macro_export]
macro_rules! tf {
    ($tpl:literal $(, $a:expr)* $(,)?) => {
        $crate::i18n::fill($crate::i18n::tr($tpl), &[$(&$a as &dyn ::std::fmt::Display),*])
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fill_positional_and_specs() {
        assert_eq!(fill("{0} / {1}", &[&1, &"a"]), "1 / a");
        assert_eq!(fill("{1}-{0}", &[&1, &2]), "2-1");
        assert_eq!(fill("{0:.1} MB", &[&1.234f64]), "1.2 MB");
        assert_eq!(fill("{{x}} {0}", &[&5]), "{x} 5");
        assert_eq!(fill("{} 和 {}", &[&"a", &"b"]), "a 和 b");
        assert_eq!(fill("{0:>3}", &[&7]), "  7");
    }
    #[test]
    fn context_marker_is_hidden_in_chinese() {
        set(Lang::Zh);
        assert_eq!(tr("精选§动作"), "精选");
        assert_eq!(tr("普通文字"), "普通文字");
    }
    #[test]
    fn table_parses_and_covers_tabs() {
        let t = table();
        assert!(!t.is_empty());
        for (zh, v) in t {
            // 占位符个数必须一致，否则参数会丢
            let n = |s: &str| s.matches('{').count() - 2 * s.matches("{{").count();
            assert_eq!(n(zh), n(v[0]), "ja 占位符不一致：{zh}");
            assert_eq!(n(zh), n(v[1]), "en 占位符不一致：{zh}");
        }
    }
}
