//! `litboard://` 深链解析与安全外链打开（对齐 `electron/main.js` 与 `js/agentoutputs.js`）。

use crate::services::PlatformError;
use litboard_types::PaperId;
use std::process::Command;

/// 解析后的 LitBoard 深链目标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeepLinkTarget {
    /// 跳转到指定文献、附件、批注或物理页码。
    Paper {
        /// 目标文献标识。
        paper_id: PaperId,
        /// 可选附件标识。
        attachment_id: String,
        /// 可选批注标识。
        annotation_id: String,
        /// 1 基目标页码（0 表示未指定）。
        page: u32,
    },
    /// AI 助手已登记输出文件或附件深链。
    AgentOutput {
        /// 原始深链字符串。
        output_url: String,
    },
}

/// 校验标识段是否符合 `[A-Za-z0-9_-]{1,120}` 约束。
fn valid_id_segment(raw: &str) -> Option<&str> {
    let valid = !raw.is_empty()
        && raw.len() <= 120
        && raw.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    valid.then_some(raw)
}

/// 校验 AI 输出文件 ID（`o` + 32 位小写十六进制）。
fn valid_output_id(raw: &str) -> bool {
    raw.len() == 33
        && raw.starts_with('o')
        && raw.as_bytes()[1..].iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// 解析 `js/agentoutputs.js` 约定的三种 `litboard://open/*` 登记链接。
fn parse_agent_output_path(path: &str, full_url: &str) -> Option<DeepLinkTarget> {
    if let Some(rest) = path.strip_prefix("output/") {
        let (session_id, out_id) = rest.split_once('/')?;
        if valid_id_segment(session_id).is_some() && valid_output_id(out_id) {
            return Some(DeepLinkTarget::AgentOutput { output_url: full_url.to_owned() });
        }
    } else if let Some(rest) = path.strip_prefix("item-file/") {
        let (paper_id, att_id) = rest.split_once('/')?;
        if valid_id_segment(paper_id).is_some() && valid_id_segment(att_id).is_some() {
            return Some(DeepLinkTarget::AgentOutput { output_url: full_url.to_owned() });
        }
    } else if let Some(rest) = path.strip_prefix("session-file/") {
        let (session_id, file_seg) = rest.split_once('/')?;
        let safe_file = !file_seg.is_empty()
            && file_seg != "."
            && file_seg != ".."
            && !file_seg.contains('/')
            && !file_seg.contains('\\')
            && !file_seg.contains("..");
        if valid_id_segment(session_id).is_some() && safe_file {
            return Some(DeepLinkTarget::AgentOutput { output_url: full_url.to_owned() });
        }
    }
    None
}

/// 解析 `litboard://open/...` 深链（忽略大小写协议名与 `#fragment`）。
pub fn parse_litboard_url(raw: &str) -> Option<DeepLinkTarget> {
    let trimmed = raw.trim();
    if trimmed.len() < "litboard://".len() || !trimmed[..11].eq_ignore_ascii_case("litboard://") {
        return None;
    }
    let without_frag = trimmed[11..].split('#').next().unwrap_or("");
    let (host_and_path, query) = without_frag.split_once('?').unwrap_or((without_frag, ""));
    let (host, path) = host_and_path.split_once('/')?;
    if !host.eq_ignore_ascii_case("open") {
        return None;
    }
    if query.is_empty() && let Some(out) = parse_agent_output_path(path, trimmed) {
        return Some(out);
    }
    let paper_seg = path.strip_prefix("paper/")?;
    let paper_id = PaperId::new(valid_id_segment(paper_seg)?).ok()?;
    let (mut attachment_id, mut annotation_id, mut page) = (String::new(), String::new(), 0_u32);
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match k {
            "attachment" => attachment_id = valid_id_segment(v).unwrap_or_default().to_owned(),
            "annotation" => annotation_id = valid_id_segment(v).unwrap_or_default().to_owned(),
            "page" => page = v.parse::<u32>().unwrap_or(0),
            _ => {}
        }
    }
    Some(DeepLinkTarget::Paper { paper_id, attachment_id, annotation_id, page })
}

/// 仅放行带有效主机的 `http://` 与 `https://` 外链，拦截危险协议与控制字符。
pub fn safe_external_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let safe_chars = !trimmed.bytes().any(|b| b.is_ascii_control() || matches!(b, b' ' | b'"' | b'\'' | b'`'));
    (!host.is_empty() && safe_chars).then(|| trimmed.to_owned())
}

/// 使用系统默认浏览器安全打开外部链接（Windows 绕过 `cmd.exe` 防止 `&` 等元字符注入）。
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
