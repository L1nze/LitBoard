//! 解析文献和登记文件深链，并安全打开网页外链。

use crate::services::PlatformError;
use litboard_types::PaperId;
use std::process::Command;

/// 解析后的 LitBoard 深链目标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeepLinkTarget {
    /// 跳转到指定文献、附件、批注或位置。
    Paper {
        /// 目标文献标识。
        paper_id: PaperId,
        /// 可选附件标识。
        attachment_id: String,
        /// 可选批注标识。
        annotation_id: String,
        /// 一基页码，零表示未指定。
        page: u32,
        /// 可选 EPUB CFI。
        epubcfi: String,
    },
    /// AI 助手已登记输出文件或附件深链。
    AgentOutput {
        /// 原始深链字符串。
        output_url: String,
    },
}

/// 文件链接仅包含登记身份。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileLinkTarget {
    /// 主库文献及附件标识。
    Item {
        /// 文献标识。
        paper_id: PaperId,
        /// 精确附件标识。
        attachment_id: String,
    },
    /// 会话标识及附件文件名。
    SessionFile {
        /// 附件所属会话。
        session_id: String,
        /// 附件登记名。
        name: String,
    },
    /// 会话标识及输出登记号。
    Output {
        /// 输出所属会话。
        session_id: String,
        /// 输出登记标识。
        output_id: String,
    },
}

/// 校验受限的标识段。
fn valid_id(raw: &str) -> Option<&str> {
    (!raw.is_empty() && raw.len() <= 120
        && raw.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
        .then_some(raw)
}

/// 校验输出登记号。
fn valid_output_id(raw: &str) -> bool {
    raw.len() == 33 && raw.starts_with('o')
        && raw.as_bytes()[1..].iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// 严格解码单层百分号转义。
fn decode(raw: &str) -> Option<String> {
    let mut result = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        let decoded = if b == b'%' {
            let hi = char::from(bytes.next()?).to_digit(16)?;
            let lo = char::from(bytes.next()?).to_digit(16)?;
            (hi * 16 + lo) as u8
        } else { b };
        result.push(decoded);
    }
    let text = String::from_utf8(result).ok()?;
    (!text.chars().any(char::is_control)).then_some(text)
}

/// 编码 URI 组件及 Markdown 括号。
pub fn encode_litboard_component(raw: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// 提取协议正文并限制输入大小。
fn link_body(raw: &str) -> Option<&str> {
    let raw = raw.trim();
    if raw.len() > 16_384 || !raw.get(..11)?.eq_ignore_ascii_case("litboard://") { return None; }
    Some(&raw[11..])
}

/// 解析文件链接并拒绝路径字面量。
pub fn parse_file_link(raw: &str) -> Option<FileLinkTarget> {
    let (host, rest) = link_body(raw)?.split_once('/')?;
    if !host.eq_ignore_ascii_case("open") || rest.contains(['?', '#']) { return None; }
    let (kind, rest) = rest.split_once('/')?;
    let (owner, segment) = rest.split_once('/')?;
    let owner = valid_id(owner)?;
    match kind {
        "item-file" => Some(FileLinkTarget::Item {
            paper_id: PaperId::new(owner).ok()?, attachment_id: valid_id(segment)?.into(),
        }),
        "output" if valid_output_id(segment) => Some(FileLinkTarget::Output {
            session_id: owner.into(), output_id: segment.into(),
        }),
        "session-file" => Some(FileLinkTarget::SessionFile {
            session_id: owner.into(), name: session_filename(segment)?,
        }),
        _ => None,
    }
}

/// 限制会话附件为单个普通文件名。
fn session_filename(segment: &str) -> Option<String> {
    let name = decode(segment)?;
    (!name.is_empty() && name.len() <= 1_024 && !name.ends_with(['.', ' '])
        && !name.contains(['/', '\\', '<', '>', ':', '"', '|', '?', '*']))
        .then_some(name)
}

/// 解析两种文献定位格式和文件链接。
pub fn parse_litboard_url(raw: &str) -> Option<DeepLinkTarget> {
    if parse_file_link(raw).is_some() {
        return Some(DeepLinkTarget::AgentOutput { output_url: raw.trim().into() });
    }
    let body = link_body(raw)?.split('#').next()?;
    let (path, query) = body.split_once('?').unwrap_or((body, ""));
    let (host, rest) = path.split_once('/')?;
    let paper = if host.eq_ignore_ascii_case("open") { rest.strip_prefix("paper/")? }
        else if host.eq_ignore_ascii_case("paper") { rest }
        else { return None; };
    parse_paper(PaperId::new(valid_id(&decode(paper)?)?).ok()?, query)
}

/// 解析页码、附件、批注和 CFI 参数。
fn parse_paper(paper_id: PaperId, query: &str) -> Option<DeepLinkTarget> {
    let (mut attachment, mut annotation, mut cfi, mut page) = (None, None, None, None);
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = decode(key)?;
        match key.as_str() {
            "attachment" | "att" if attachment.is_none() => attachment = Some(valid_id(&decode(value)?)?.to_owned()),
            "annotation" | "ann" if annotation.is_none() => annotation = Some(valid_id(&decode(value)?)?.to_owned()),
            "epubcfi" if cfi.is_none() => cfi = Some(decode(value)?.chars().take(2_001).collect::<String>()),
            "page" if page.is_none() => page = Some(decode(value)?.parse::<u32>().ok().filter(|&p| p > 0)?),
            "attachment" | "att" | "annotation" | "ann" | "page" | "epubcfi" => return None,
            _ => {}
        }
    }
    if cfi.as_ref().is_some_and(|c| c.is_empty() || c.chars().count() > 2_000) { return None; }
    Some(DeepLinkTarget::Paper {
        paper_id, attachment_id: attachment.unwrap_or_default(), annotation_id: annotation.unwrap_or_default(),
        page: page.unwrap_or(0), epubcfi: cfi.unwrap_or_default(),
    })
}

/// 检查 CFI 严格解码及附件路径边界。
#[test]
fn accepts_encoded_cfi_and_rejects_ambiguous_targets() {
    let url = "litboard://paper/p?%61tt=book&ann=mark&epubcfi=epubcfi%28%2F6%2F4%21%2F4%2F2%2F1%3A2%29";
    let Some(DeepLinkTarget::Paper { attachment_id, annotation_id, epubcfi, .. }) = parse_litboard_url(url) else { panic!("CFI 解析失败") };
    assert_eq!(attachment_id, "book");
    assert_eq!(annotation_id, "mark");
    assert_eq!(epubcfi, "epubcfi(/6/4!/4/2/1:2)");
    for raw in [
        "litboard://open/paper/p?attachment",
        "litboard://paper/p?attachment=one&att=other",
        "litboard://paper/p?attachment=%2Ftmp",
        "litboard://paper/p?ann=%GG",
        "litboard://paper/p?page=0",
        "litboard://paper/p?page=4294967296",
        "litboard://open/session-file/s/%2E%2E%2Fsecret.txt",
        "litboard://open/session-file/s/a%5Cb.txt",
        "litboard://open/session-file/s/a%00.txt",
        "研究文章文字在这里，没有深链",
    ] {
        assert_eq!(parse_litboard_url(raw), None, "{raw}");
    }
}

/// 校验网页协议、主机和字符。
pub fn safe_external_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let safe_chars = !trimmed.bytes().any(|b| b.is_ascii_control() || matches!(b, b' ' | b'"' | b'\'' | b'`'));
    (!host.is_empty() && safe_chars).then(|| trimmed.to_owned())
}

/// 用默认浏览器打开网页链接。
pub fn open_external_url(raw: &str) -> Result<(), PlatformError> {
    let url = safe_external_url(raw).ok_or_else(|| PlatformError::UnsafeUrl(raw.to_owned()))?;
    #[cfg(target_os = "windows")]
    let status = Command::new("rundll32.exe").args(["url.dll,FileProtocolHandler", &url]).spawn();
    #[cfg(target_os = "macos")]
    let status = Command::new("open").arg(&url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let status = Command::new("xdg-open").arg(&url).spawn();
    status.map(|_| ()).map_err(|e| PlatformError::Io(e.to_string()))
}
