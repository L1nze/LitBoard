//! 扩展桥接请求/响应 DTO 与 DOI、标题、PDF 字节校验辅助函数。

use serde::{Deserialize, Serialize};

/// 浏览器扩展「查重」请求载荷。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeCheckRequest {
    /// 待查重的 DOI。
    #[serde(default)]
    pub doi: String,
    /// 待查重的标题。
    #[serde(default)]
    pub title: String,
}

/// 浏览器扩展「查重」响应载荷。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeCheckResponse {
    /// 请求是否成功。
    pub ok: bool,
    /// 库内是否已存在匹配文献。
    pub exists: bool,
    /// 命中的文献 ID（未命中为 `None`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paper_id: Option<String>,
    /// 命中方式（`"doi"` / `"title"`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_by: Option<String>,
    /// 命中条目是否已挂载 PDF。
    pub pdf_attached: bool,
}

/// 浏览器扩展「一键保存」请求载荷。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeSaveRequest {
    /// DOI。
    #[serde(default, deserialize_with = "nullable")]
    pub doi: String,
    /// 标题。
    #[serde(default, deserialize_with = "nullable")]
    pub title: String,
    /// 页面 URL。
    #[serde(default, deserialize_with = "nullable")]
    pub url: String,
    /// 作者列表。
    #[serde(default, deserialize_with = "nullable")]
    pub authors: Vec<String>,
    /// 年份。
    #[serde(default, deserialize_with = "deserialize_year")]
    pub year: Option<i64>,
    /// 期刊或会议名。
    #[serde(default, deserialize_with = "nullable")]
    pub venue: String,
    /// 摘要。
    #[serde(rename = "abstract", default, deserialize_with = "nullable")]
    pub abstract_text: String,
    /// 是否采自文章正文的正式摘要。
    #[serde(default, deserialize_with = "nullable")]
    pub abstract_from_article: bool,
    /// 扩展来源信息，只落库协议认可的摘要预览。
    #[serde(default)]
    pub source_meta: serde_json::Value,
    /// 页面采集器诊断。
    #[serde(default, deserialize_with = "nullable")]
    pub translator_error: String,
    /// 标签列表。
    #[serde(default, deserialize_with = "nullable")]
    pub tags: Vec<String>,
    /// 期刊标识。
    #[serde(default, deserialize_with = "nullable")]
    pub issn: String,
    /// 卷号。
    #[serde(default, deserialize_with = "nullable")]
    pub volume: String,
    /// 期号。
    #[serde(default, deserialize_with = "nullable")]
    pub issue: String,
    /// 页码。
    #[serde(default, deserialize_with = "nullable")]
    pub pages: String,
    /// 出版日期。
    #[serde(default, deserialize_with = "nullable")]
    pub date: String,
    /// 文献类型。
    #[serde(default, deserialize_with = "nullable")]
    pub entry_type: String,
    /// 来源类型。
    #[serde(default, deserialize_with = "nullable")]
    pub source_type: String,
    /// 出版社。
    #[serde(default, deserialize_with = "nullable")]
    pub publisher: String,
    /// 书号。
    #[serde(default, deserialize_with = "nullable")]
    pub isbn: String,
    /// 语言。
    #[serde(default, deserialize_with = "nullable")]
    pub language: String,
    /// 论文下载地址。
    #[serde(default, deserialize_with = "nullable")]
    pub pdf_url: String,
    /// 开放获取地址。
    #[serde(default, deserialize_with = "nullable")]
    pub oa_url: String,
    /// 页面列出的附加文档。
    #[serde(default, deserialize_with = "nullable")]
    pub attachments: Vec<BridgeFile>,
    /// 可选目标文件夹 ID。
    #[serde(default, deserialize_with = "nullable")]
    pub folder_id: String,
}

/// 只接受扩展提供的链接，不信任本机路径。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeFile {
    /// 附件地址。
    #[serde(default, deserialize_with = "nullable")]
    pub url: String,
    /// 原始名称。
    #[serde(default, deserialize_with = "nullable")]
    pub file_name: String,
}

/// 接受旧扩展的年份、完整日期和空值。
fn deserialize_year<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<i64>, D::Error> {
    let value = serde_json::Value::deserialize(input)?;
    let year = match value {
        serde_json::Value::Number(number) => number.as_i64(),
        serde_json::Value::String(text) => text.split(|ch: char| !ch.is_ascii_digit())
            .find(|part| part.len() == 4)
            .and_then(|part| part.parse().ok()),
        _ => None,
    };
    Ok(year.filter(|year| (1000..=2999).contains(year)))
}

/// 缺少可选元数据时沿用默认值。
fn nullable<'de, D, T>(input: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(input)?.unwrap_or_default())
}

/// 浏览器扩展收藏响应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeSaveResponse {
    /// 操作是否成功。
    pub ok: bool,
    /// 文献 ID。
    pub id: String,
    /// 文献标题。
    pub title: String,
    /// 是否命中已有条目去重。
    pub duplicated: bool,
    /// 条目当前是否已带 PDF 附件。
    pub pdf_attached: bool,
    /// 是否存在后台补全任务。
    pub enrich_pending: bool,
}

/// PDF 挂载响应载荷。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeAttachResponse {
    /// 操作是否成功。
    pub ok: bool,
    /// 是否成功挂载 PDF。
    pub attached: bool,
    /// 失败时的错误提示。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// 暴露给扩展 popup 的扁平化文件夹树项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeFolderItem {
    /// 文件夹 ID。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 父文件夹 ID。
    pub parent_id: String,
    /// 层级深度（根目录为 0）。
    pub depth: usize,
}

/// 规范化 DOI（去除 `doi:` 或 `https://doi.org/` 前缀）。
pub fn clean_doi(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    for prefix in [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
        "doi.org/",
        "dx.doi.org/",
        "doi:",
    ] {
        if lower.starts_with(prefix) {
            return trimmed[prefix.len()..].trim().to_owned();
        }
    }
    trimmed.to_owned()
}

/// 规范化文献标题用于宽松去重（忽略大小写与非字母数字字符）。
pub fn normalize_title(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// 校验 PDF 魔数头（前 1024 字节含 `%PDF-` 且非空）。
pub fn is_valid_pdf_bytes(bytes: &[u8]) -> bool {
    if bytes.len() < 8 {
        return false;
    }
    let head = &bytes[..bytes.len().min(1024)];
    head.windows(5).any(|w| w == b"%PDF-")
}

/// 解码 Base64 编码的 PDF 字节（兼容旧版扩展 `/attach-pdf` JSON 路径）。
pub fn decode_base64_pdf(input: &str) -> Result<Vec<u8>, String> {
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.is_empty() || !clean.len().is_multiple_of(4) {
        return Err("无效 Base64 编码".into());
    }
    let chunks: Vec<&[u8]> = clean.chunks(4).collect();
    let mut out = Vec::with_capacity(chunks.len() * 3);
    for (idx, chunk) in chunks.iter().enumerate() {
        let is_last = idx + 1 == chunks.len();
        let v0 = b64_val(chunk[0])?;
        let v1 = b64_val(chunk[1])?;
        out.push((v0 << 2) | (v1 >> 4));
        if chunk[2] == b'=' {
            if !is_last || chunk[3] != b'=' {
                return Err("Base64 填充非法".into());
            }
            continue;
        }
        let v2 = b64_val(chunk[2])?;
        out.push((v1 << 4) | (v2 >> 2));
        if chunk[3] == b'=' {
            if !is_last { return Err("Base64 填充非法".into()); }
            continue;
        }
        let v3 = b64_val(chunk[3])?;
        out.push((v2 << 6) | v3);
    }
    Ok(out)
}

fn b64_val(byte: u8) -> Result<u8, String> {
    match byte {
        b'A'..=b'Z' => Ok(byte - b'A'),
        b'a'..=b'z' => Ok(byte - b'a' + 26),
        b'0'..=b'9' => Ok(byte - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => Err("Base64 含非法字符".into()),
    }
}
