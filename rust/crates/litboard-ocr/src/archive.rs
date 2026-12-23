//! PaddleOCR `.tar` 模型包解包与 `inference.yml` 内嵌字典解析器。

use crate::OcrError;
use std::fs;
use std::io::{Cursor, Read};
use std::path::Path;
use tar::Archive;

/// 从 `.tar` 模型包提取出的 ONNX 模型权重与配置文本。
#[derive(Debug, Clone)]
pub struct ExtractedModelBundle {
    /// ONNX 模型二进制字节（`inference.onnx`）。
    pub onnx_bytes: Vec<u8>,
    /// 推理配置文件文本（`inference.yml`，可为空）。
    pub inference_yml: String,
}

/// 限量读取模型包，保护本地缓存加载。
pub fn extract_model_tar(tar_path: &Path) -> Result<ExtractedModelBundle, OcrError> {
    let file = fs::File::open(tar_path).map_err(|e| OcrError::Io(e.to_string()))?;
    let mut bytes = Vec::new();
    file.take((256 << 20) + 1).read_to_end(&mut bytes).map_err(|e| OcrError::Io(e.to_string()))?;
    if bytes.len() > 256 << 20 { return Err(OcrError::Engine("模型包过大".into())); }
    extract_model_tar_bytes(&bytes)
}

/// 仅提取常规文件中的模型与参数。
pub fn extract_model_tar_bytes(tar_bytes: &[u8]) -> Result<ExtractedModelBundle, OcrError> {
    let mut archive = Archive::new(Cursor::new(tar_bytes));
    let entries = archive
        .entries()
        .map_err(|e| OcrError::Engine(format!("解析模型 tar 目录失败：{e}")))?;
    let mut onnx_bytes = Vec::new();
    let mut inference_yml = String::new();
    for entry_res in entries {
        let mut entry = entry_res.map_err(|e| OcrError::Engine(format!("读取 tar 项失败：{e}")))?;
        if !entry.header().entry_type().is_file() { continue; }
        let path = entry.path().map_err(|e| OcrError::Engine(e.to_string()))?;
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if name.eq_ignore_ascii_case("inference.onnx")
            || (onnx_bytes.is_empty() && name.ends_with(".onnx"))
        {
            onnx_bytes.clear();
            entry.read_to_end(&mut onnx_bytes).map_err(|e| OcrError::Io(e.to_string()))?;
        } else if name.eq_ignore_ascii_case("inference.yml")
            || (inference_yml.is_empty() && name.ends_with(".yml"))
        {
            if entry.size() > 8 << 20 { return Err(OcrError::Engine("字典文件过大".into())); }
            inference_yml.clear();
            entry.read_to_string(&mut inference_yml).map_err(|e| OcrError::Io(e.to_string()))?;
        }
    }
    if onnx_bytes.is_empty() {
        return Err(OcrError::Engine("模型 tar 包内未找到 inference.onnx".into()));
    }
    Ok(ExtractedModelBundle { onnx_bytes, inference_yml })
}

/// 解析 PaddleX `inference.yml` 中 `PostProcess.character_dict` 字符表。
pub fn parse_character_dict(yml: &str) -> Result<Vec<String>, OcrError> {
    let mut in_dict = false;
    let mut dict_indent = 0usize;
    let mut chars = Vec::new();
    for raw_line in yml.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - trimmed.len();
        if !in_dict {
            if trimmed.starts_with("character_dict:") {
                if let Some(inline) = parse_inline_yaml_list(trimmed) {
                    return Ok(inline);
                }
                in_dict = true;
                dict_indent = indent;
            }
            continue;
        }
        if let Some(item) = parse_yaml_list_item(trimmed) {
            chars.push(item);
        } else if indent <= dict_indent {
            break;
        }
    }
    if chars.is_empty() {
        return Err(OcrError::Engine("inference.yml 未解析到 PostProcess.character_dict".into()));
    }
    Ok(chars)
}

/// 解析单行 `- <item>` 字典条目，非列表项返回 `None`。
fn parse_yaml_list_item(trimmed: &str) -> Option<String> {
    let rest = trimmed.strip_prefix('-')?;
    (rest.is_empty() || rest.starts_with(' '))
        .then(|| decode_yaml_scalar(rest.strip_prefix(' ').unwrap_or(rest)))
}

/// 兼容单行数组形态 `character_dict: ["a", "b"]`。
fn parse_inline_yaml_list(trimmed: &str) -> Option<Vec<String>> {
    let after = trimmed.strip_prefix("character_dict:")?.trim();
    if !after.starts_with('[') || !after.ends_with(']') {
        return None;
    }
    let inner = &after[1..after.len() - 1];
    let items: Vec<String> = inner
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(decode_yaml_scalar)
        .collect();
    (!items.is_empty()).then_some(items)
}

/// 解码单行 YAML 标量（支持单引号 `''` 转义、双引号转义与裸字符）。
fn decode_yaml_scalar(raw: &str) -> String {
    let s = raw.trim();
    if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        return s[1..s.len() - 1].replace("''", "'");
    }
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        return unescape_double_quoted(&s[1..s.len() - 1]);
    }
    s.to_owned()
}

/// 解析双引号 YAML 字符串中的常见转义与 `\uXXXX` Unicode 码位。
fn unescape_double_quoted(inner: &str) -> String {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                if let Ok(code) = u32::from_str_radix(&hex, 16)
                    && let Some(ch) = char::from_u32(code)
                {
                    out.push(ch);
                }
            }
            Some(other) => out.push(other),
            None => break,
        }
    }
    out
}
