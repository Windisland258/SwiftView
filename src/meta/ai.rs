//! AI 绘图元数据识别：
//! - A1111 / Forge / SD.Next：PNG `parameters` 或 JPEG/WebP EXIF UserComment
//! - NovelAI：PNG `Comment`(JSON) + `Description`，`Software` = NovelAI
//! - ComfyUI：PNG `prompt`(API 图 JSON) / `workflow`

use serde_json::Value;

pub struct AiMeta {
    pub tool: &'static str,
    pub positive: String,
    pub negative: String,
    pub params: Vec<(String, String)>,
    /// 原始文本，用于“复制全部”
    pub raw: String,
}

pub fn detect(texts: &mut Vec<(String, String)>) -> Option<AiMeta> {
    let find = |texts: &[(String, String)], k: &str| texts.iter().position(|(key, _)| key.eq_ignore_ascii_case(k));

    // A1111 / Forge
    for k in ["parameters", "UserComment"] {
        if let Some(i) = find(texts, k)
            && let Some(m) = parse_a1111(&texts[i].1)
        {
            texts.remove(i);
            return Some(m);
        }
    }
    // NovelAI
    if let Some(i) = find(texts, "Comment")
        && let Ok(v) = serde_json::from_str::<Value>(&texts[i].1)
        && (v.get("uc").is_some() || v.get("v4_prompt").is_some())
    {
        let raw = texts[i].1.clone();
        texts.remove(i);
        let desc = find(texts, "Description").map(|j| texts.remove(j).1);
        return Some(parse_novelai(&v, desc, raw));
    }
    // ComfyUI
    if let Some(i) = find(texts, "prompt")
        && let Ok(v) = serde_json::from_str::<Value>(&texts[i].1)
        && v.is_object()
    {
        let raw = texts[i].1.clone();
        texts.remove(i);
        // workflow 体积很大，只留在“其他文本”里供复制
        return Some(parse_comfy(&v, raw));
    }
    None
}

fn parse_a1111(text: &str) -> Option<AiMeta> {
    let text = text.trim();
    // 参数行：最后一行且以 "Steps:" 开头（或包含 "Steps: "）
    let (body, param_line) = match text.rfind("\nSteps: ") {
        Some(p) => (&text[..p], &text[p + 1..]),
        None if text.starts_with("Steps: ") => ("", text),
        None => return None,
    };
    let (positive, negative) = match body.find("Negative prompt:") {
        Some(p) => (body[..p].trim(), body[p + "Negative prompt:".len()..].trim()),
        None => (body.trim(), ""),
    };
    Some(AiMeta {
        tool: "Stable Diffusion WebUI",
        positive: positive.to_string(),
        negative: negative.to_string(),
        params: split_params(param_line.lines().next().unwrap_or("")),
        raw: text.to_string(),
    })
}

/// "Steps: 20, Sampler: DPM++ 2M, Lora hashes: \"a: 1, b: 2\"" → 键值对（尊重引号）
fn split_params(line: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut items = Vec::new();
    for c in line.chars() {
        match c {
            '"' => {
                in_q = !in_q;
                cur.push(c);
            }
            ',' if !in_q => items.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    items.push(cur);
    for it in items {
        let it = it.trim();
        if let Some((k, v)) = it.split_once(':') {
            out.push((k.trim().to_string(), v.trim().trim_matches('"').to_string()));
        } else if !it.is_empty() && let Some(last) = out.last_mut() {
            last.1.push_str(", ");
            last.1.push_str(it);
        }
    }
    out
}

fn parse_novelai(v: &Value, desc: Option<String>, raw: String) -> AiMeta {
    let s = |k: &str| v.get(k).map(json_str);
    let positive = s("prompt")
        .or_else(|| v.pointer("/v4_prompt/caption/base_caption").map(json_str))
        .or(desc)
        .unwrap_or_default();
    let negative = s("uc").or_else(|| v.pointer("/v4_negative_prompt/caption/base_caption").map(json_str)).unwrap_or_default();
    let mut params = Vec::new();
    for (k, label) in [
        ("steps", "Steps"),
        ("sampler", "Sampler"),
        ("scale", "CFG scale"),
        ("cfg_rescale", "CFG rescale"),
        ("seed", "Seed"),
        ("noise_schedule", "Schedule"),
        ("width", "Width"),
        ("height", "Height"),
        ("strength", "Strength"),
    ] {
        if let Some(x) = s(k) {
            params.push((label.to_string(), x));
        }
    }
    AiMeta { tool: "NovelAI", positive, negative, params, raw }
}

fn parse_comfy(graph: &Value, raw: String) -> AiMeta {
    let nodes = graph.as_object().cloned().unwrap_or_default();
    let class = |n: &Value| n.get("class_type").and_then(Value::as_str).unwrap_or("").to_string();
    // 沿着链接找到文本：["节点id", 输出序号]
    fn text_of(nodes: &serde_json::Map<String, Value>, link: &Value, depth: u8) -> Option<String> {
        if depth > 8 {
            return None;
        }
        if let Some(s) = link.as_str() {
            return Some(s.to_string());
        }
        let id = link.get(0)?.as_str().map(str::to_string).or_else(|| link.get(0)?.as_u64().map(|n| n.to_string()))?;
        let node = nodes.get(&id)?;
        let inputs = node.get("inputs")?;
        for k in ["text", "text_g", "prompt", "conditioning", "positive", "string", "value"] {
            if let Some(v) = inputs.get(k)
                && let Some(t) = text_of(nodes, v, depth + 1)
            {
                return Some(t);
            }
        }
        None
    }

    let mut positive = String::new();
    let mut negative = String::new();
    let mut params = Vec::new();
    let sampler = nodes.values().find(|n| class(n).starts_with("KSampler"));
    if let Some(ks) = sampler
        && let Some(inp) = ks.get("inputs")
    {
        positive = inp.get("positive").and_then(|l| text_of(&nodes, l, 0)).unwrap_or_default();
        negative = inp.get("negative").and_then(|l| text_of(&nodes, l, 0)).unwrap_or_default();
        for (k, label) in [
            ("seed", "Seed"),
            ("noise_seed", "Seed"),
            ("steps", "Steps"),
            ("cfg", "CFG scale"),
            ("sampler_name", "Sampler"),
            ("scheduler", "Scheduler"),
            ("denoise", "Denoise"),
        ] {
            if let Some(v) = inp.get(k).filter(|v| !v.is_array()) {
                params.push((label.to_string(), json_str(v)));
            }
        }
    }
    if positive.is_empty() {
        // 兜底：列出所有 CLIPTextEncode 文本
        let all: Vec<String> = nodes
            .values()
            .filter(|n| class(n).contains("TextEncode"))
            .filter_map(|n| n.pointer("/inputs/text").and_then(Value::as_str).map(str::to_string))
            .collect();
        positive = all.join("\n\n---\n\n");
    }
    for n in nodes.values() {
        let c = class(n);
        if c.contains("CheckpointLoader")
            && let Some(m) = n.pointer("/inputs/ckpt_name").and_then(Value::as_str)
        {
            params.insert(0, ("Model".into(), m.to_string()));
        }
        if c.contains("LoraLoader")
            && let Some(m) = n.pointer("/inputs/lora_name").and_then(Value::as_str)
        {
            let w = n.pointer("/inputs/strength_model").map(json_str).unwrap_or_default();
            params.push(("LoRA".into(), format!("{m} ({w})")));
        }
        if c == "EmptyLatentImage"
            && let (Some(w), Some(h)) = (n.pointer("/inputs/width"), n.pointer("/inputs/height"))
        {
            params.push(("Size".into(), format!("{}x{}", json_str(w), json_str(h))));
        }
    }
    AiMeta { tool: "ComfyUI", positive, negative, params, raw }
}

fn json_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a1111() {
        let t = "1girl, solo\nNegative prompt: lowres, bad\nSteps: 20, Sampler: DPM++ 2M, CFG scale: 7, Lora hashes: \"a: 1, b: 2\", Seed: 42";
        let m = parse_a1111(t).unwrap();
        assert_eq!(m.positive, "1girl, solo");
        assert_eq!(m.negative, "lowres, bad");
        assert!(m.params.contains(&("Lora hashes".into(), "a: 1, b: 2".into())));
        assert!(m.params.contains(&("Seed".into(), "42".into())));
    }
    #[test]
    fn comfy() {
        let g: Value = serde_json::from_str(r#"{"3":{"class_type":"KSampler","inputs":{"seed":5,"steps":30,"cfg":6.5,"sampler_name":"euler","positive":["6",0],"negative":["7",0]}},"6":{"class_type":"CLIPTextEncode","inputs":{"text":"a cat"}},"7":{"class_type":"CLIPTextEncode","inputs":{"text":"blurry"}},"4":{"class_type":"CheckpointLoaderSimple","inputs":{"ckpt_name":"sdxl.safetensors"}}}"#).unwrap();
        let m = parse_comfy(&g, String::new());
        assert_eq!(m.positive, "a cat");
        assert_eq!(m.negative, "blurry");
        assert_eq!(m.params[0].1, "sdxl.safetensors");
    }
}
