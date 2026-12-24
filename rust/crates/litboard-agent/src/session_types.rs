//! 会话文档数据模型、Windows 安全目录/文件名消毒、UTC 时间格式化与 Markdown 导出渲染。

use crate::convert::ChatMessage;
#[path = "session_turns.rs"]
mod session_turns;
pub use session_turns::{user_turn_for_message, user_turn_indices};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const WINDOWS_RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

static SESSION_ID_SEQ: AtomicU64 = AtomicU64::new(1);

/// 会话附件登记项（兼容 `ai-session.json` 的 `relPath` 与 `electron/sessions.js` 的 `file`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionAttachment {
    /// 附件标识。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// 原始文件名。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// 会话内相对路径（固定位于 `附件/` 下）。
    #[serde(alias = "file", default)]
    pub rel_path: String,
    /// 展示标签。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// 可选 MIME 类型。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mime: String,
    /// 文件字节大小。
    #[serde(default)]
    pub size: u64,
    /// 登记时间（ISO-8601 UTC）。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub added_at: String,
    /// 由下载工具绑定的调研文献身份；普通上传与旧登记默认为空。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub research_work_id: String,
    /// 由宿主计算的下载 PDF 指纹，用于收入主库时重新核验。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fingerprint: String,
}

/// 分叉来源记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkOrigin {
    /// 源会话 ID。
    pub session_id: String,
    /// 分叉截断的消息下标（含）。
    pub message_index: usize,
}

/// 磁盘持久化会话事实源（对应 `session.json`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionDocument {
    /// 文档格式版本（固定 1）。
    #[serde(default = "default_doc_version")]
    pub v: u32,
    /// 稳定会话 ID（如 `s1122334455667788`）。
    pub id: String,
    /// 会话标题。
    #[serde(default)]
    pub title: String,
    /// 创建时间（ISO-8601 UTC）。
    #[serde(default)]
    pub created_at: String,
    /// 最后更新时间（ISO-8601 UTC）。
    #[serde(default)]
    pub updated_at: String,
    /// 当前会话使用的模型名称。
    #[serde(default)]
    pub model: String,
    /// 当前活动轮次 ID。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub turn_id: String,
    /// 是否正在流式生成（用于防止忙碌时分叉或重启后识别中断）。
    #[serde(default)]
    pub streaming: bool,
    /// 是否正在执行上下文压缩。
    #[serde(default)]
    pub compact_busy: bool,
    /// 最近一次 checkpoint 阶段标记。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub checkpoint_phase: String,
    /// 可选分叉来源。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<ForkOrigin>,
    /// 对话消息历史。
    #[serde(default)]
    pub messages: Vec<ChatMessage>,
    /// 当前分支压缩时提交的归档引用。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan_archives: Vec<crate::plan::PlanArchive>,
    /// 按轮次记录用户提供的已登记附件。
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub turn_attachments: std::collections::BTreeMap<String, Vec<String>>,
    /// 编辑或重新生成时保留被替换的历史。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edit_history: Vec<Vec<ChatMessage>>,
    /// 主进程独占管理的会话附件登记表。
    #[serde(default)]
    pub attachments: Vec<SessionAttachment>,
    /// 主进程写入的输出登记，兼容旧会话。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_outputs: Vec<crate::file_tools::session_links::SessionFileOutput>,
}

/// 默认会话文档版本号。
fn default_doc_version() -> u32 {
    1
}

/// 根目录 `index.json` 单条轻量索引项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionIndexEntry {
    /// 会话 ID。
    pub id: String,
    /// 会话标题。
    pub title: String,
    /// 相对 `<root>/会话记录` 的目录路径（如 `20261015/标题 01`）。
    pub dir: String,
    /// 创建时间。
    pub created_at: String,
    /// 最后更新时间。
    pub updated_at: String,
    /// 消息条数。
    pub msg_count: usize,
}

/// 根目录 `index.json` 聚合索引结构。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionIndex {
    /// 索引版本号（固定 1）。
    pub version: u32,
    /// 按更新时间倒序排列的会话清单。
    pub sessions: Vec<SessionIndexEntry>,
}

impl Default for SessionIndex {
    fn default() -> Self {
        Self { version: 1, sessions: Vec::new() }
    }
}

/// 生成唯一会话 ID（`s<16位十六进制>`）。
pub fn generate_session_id() -> String {
    let seq = SESSION_ID_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    let mixed = nanos ^ seq.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    format!("s{mixed:016x}")
}

/// 返回当前 UTC 的 `(YYYYMMDD, YYYY-MM-DDTHH:MM:SS.mmmZ)` 字符串对。
pub fn utc_date_and_iso_now() -> (String, String) {
    let dur = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let total_secs = dur.as_secs() as i64;
    let millis = dur.subsec_millis();
    let days = total_secs.div_euclid(86_400);
    let rem = total_secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    (
        format!("{year:04}{month:02}{day:02}"),
        format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{millis:03}Z"),
    )
}

/// Howard Hinnant 算法：自 Unix 纪元天数换算公历年月日。
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + i64::from(m <= 2), m as u32, d as u32)
}

/// Windows 安全文件名/目录名主干消毒：剔除非法字符、保留名加 `_`、去尾部点与空白。
pub fn sanitize_file_stem(value: &str, max_len: usize) -> String {
    let cap = max_len.max(1);
    let cleaned: String = value
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) || (c as u32) < 0x20 { ' ' } else { c })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut s: String = collapsed.chars().take(cap).collect();
    while s.ends_with(' ') || s.ends_with('.') {
        s.pop();
    }
    if s.is_empty() {
        return "未命名".to_string();
    }
    let base = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    if WINDOWS_RESERVED.contains(&base.as_str()) {
        s.push('_');
    }
    s
}

/// 生成 `<消毒标题> <两位序号>` 会话目录名。
pub fn session_dir_name(title: &str, seq: usize) -> String {
    format!("{} {:02}", sanitize_file_stem(title, 50), seq.max(1))
}

/// 从首条用户消息提炼会话标题（最多 20 字符，超长加省略号）。
pub fn session_title_from(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return "新会话".to_string();
    }
    let chars: Vec<char> = collapsed.chars().collect();
    if chars.len() <= 20 {
        collapsed
    } else {
        format!("{}…", chars[..20].iter().collect::<String>())
    }
}

/// 落盘前瘦身：确保版本为 1 且超长工具结果截断在 `cap` 字符以内。
pub fn sanitize_session_for_disk(mut doc: SessionDocument, cap: usize) -> SessionDocument {
    let limit = cap.max(500);
    doc.v = 1;
    for msg in &mut doc.messages {
        if msg.role == "tool" && msg.content.chars().count() > limit {
            let total = msg.content.chars().count();
            let head: String = msg.content.chars().take(limit).collect();
            msg.content = format!("{head}\n…[已截断，原长 {total} 字符]");
        }
    }
    doc
}

/// 将会话文档渲染为只读导出物 `会话记录.md`。
pub fn render_session_markdown(doc: &SessionDocument) -> String {
    let mut lines = vec![
        format!("# {}", if doc.title.is_empty() { "未命名会话" } else { &doc.title }),
        String::new(),
        format!("- 会话 ID：`{}`", doc.id),
        format!("- 创建：{}", doc.created_at),
        format!("- 更新：{}", doc.updated_at),
    ];
    if !doc.model.is_empty() {
        lines.push(format!("- 模型：{}", doc.model));
    }
    lines.push(String::new());
    for att in &doc.attachments {
        lines.push(format!("- 附件：`{}`", att.rel_path));
    }
    if !doc.attachments.is_empty() {
        lines.push(String::new());
    }
    lines.push("---".to_string());
    lines.push(String::new());
    for msg in &doc.messages {
        match msg.role.as_str() {
            "user" => {
                lines.push("## 用户".to_string());
                lines.push(msg.content.clone());
                lines.push(String::new());
            }
            "assistant" => {
                lines.push("## 助手".to_string());
                if !msg.content.is_empty() {
                    lines.push(msg.content.clone());
                }
                for call in &msg.tool_calls {
                    lines.push(format!("> 工具调用：`{}`", call.function.name));
                }
                lines.push(String::new());
            }
            "error" => {
                lines.push("## 错误".to_string());
                lines.push(msg.content.clone());
                lines.push(String::new());
            }
            _ => {}
        }
    }
    lines.join("\n")
}
