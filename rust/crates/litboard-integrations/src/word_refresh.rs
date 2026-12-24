//! Word 参考文献表生成与批量引文刷新：单项失败隔离恢复，不丢整批引文。

use crate::IntegrationError;
use crate::word::{
    CitationFieldPayload, WordCommand, WordWireResponse, parse_citation_field_code,
};
use litboard_protocol::{PaperSnapshot, WorkspaceSnapshot};
use std::collections::BTreeMap;

/// 内置引文与参考文献排版样式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CitationStyleKind {
    /// 顺序编码制（如 `[1, 2]` / `[1] 作者. 标题. 期刊, 年份.`）。
    #[default]
    Numeric,
    /// 作者-年份制（如 `(Smith, 2025)`）。
    AuthorYear,
}

/// 从 Word 文档读取出的单个引文域快照。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentFieldSnapshot {
    /// 文档中的原始域代码。
    pub code: String,
    /// 当前域显示结果（刷新失败时回退保留原文本）。
    pub current_text: String,
}

/// 单个引文域的刷新结果（隔离单项失败）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldRefreshOutcome {
    /// 刷新成功。
    Updated {
        /// 域序号（0 基）。
        field_index: usize,
        /// 新的渲染引文文本。
        rendered: String,
    },
    /// 单项失败并保留原文本，不影响其余引文刷新。
    Failed {
        /// 域序号（0 基）。
        field_index: usize,
        /// 失败原因。
        reason: String,
        /// 回退保留的原显示文本。
        fallback_text: String,
    },
}

/// 整篇文档批量刷新报告。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordRefreshReport {
    /// 成功刷新的域数量。
    pub succeeded: usize,
    /// 单项失败被隔离的域数量。
    pub failed: usize,
    /// 逐域刷新明细。
    pub outcomes: Vec<FieldRefreshOutcome>,
    /// 生成的参考文献表条目列表。
    pub bibliography: Vec<String>,
}

/// Word 桥接传输抽象（隔离 Windows COM / `cscript` 子进程与内存测试桩）。
pub trait WordBridgeTransport {
    /// 执行单条 Word 桥接命令并返回响应。
    fn invoke(
        &mut self,
        document_id: &str,
        command: WordCommand,
    ) -> Result<WordWireResponse, IntegrationError>;

    /// 写回前校验当前引文快照。
    fn invoke_checked(
        &mut self,
        document_id: &str,
        command: WordCommand,
        _expected: &[DocumentFieldSnapshot],
    ) -> Result<WordWireResponse, IntegrationError> {
        self.invoke(document_id, command)
    }

    /// 解除引文关联并发布到指定的新路径。
    fn unlink_to(
        &mut self,
        _document_id: &str,
        _target: &std::path::Path,
    ) -> Result<WordWireResponse, IntegrationError> {
        Err(IntegrationError::WordBridge("COPY_TARGET_UNSUPPORTED".into()))
    }
}

/// 生成顺序编码或作者-年份格式的参考文献条目列表。
pub fn generate_bibliography_entries(
    cited_ids: &[String],
    workspace: &WorkspaceSnapshot,
    style: CitationStyleKind,
) -> Vec<String> {
    let by_id: BTreeMap<&str, &PaperSnapshot> = workspace
        .papers
        .iter()
        .filter(|p| p.deleted_at.is_none())
        .map(|p| (p.id.as_str(), p))
        .collect();
    cited_ids
        .iter()
        .enumerate()
        .filter_map(|(idx, id)| by_id.get(id.as_str()).map(|p| format_bib_entry(idx + 1, p, style)))
        .collect()
}

/// 刷新文档中全部引文域与参考文献表；单项域损坏或文献缺失时隔离保留原值并继续完成整批。
pub fn refresh_document_citations<T: WordBridgeTransport>(
    transport: &mut T,
    document_id: &str,
    fields: &[DocumentFieldSnapshot],
    workspace: &WorkspaceSnapshot,
    style: CitationStyleKind,
) -> Result<WordRefreshReport, IntegrationError> {
    let by_id: BTreeMap<&str, &PaperSnapshot> = workspace
        .papers
        .iter()
        .filter(|p| p.deleted_at.is_none())
        .map(|p| (p.id.as_str(), p))
        .collect();
    let mut cite_order: Vec<String> = Vec::new();
    let mut results = Vec::with_capacity(fields.len());
    let mut codes = Vec::with_capacity(fields.len());
    let mut outcomes = Vec::with_capacity(fields.len());
    for (idx, field) in fields.iter().enumerate() {
        let outcome = refresh_single_field(idx, field, &by_id, style, &mut cite_order);
        match &outcome {
            FieldRefreshOutcome::Updated { rendered, .. } => {
                results.push(rendered.clone());
                codes.push(strip_outer_payload(&field.code));
            }
            FieldRefreshOutcome::Failed { fallback_text, .. } => {
                results.push(fallback_text.clone());
                codes.push(String::new());
            }
        }
        outcomes.push(outcome);
    }
    let bibliography = generate_bibliography_entries(&cite_order, workspace, style);
    let resp = transport.invoke(
        document_id,
        WordCommand::Apply {
            document_id: document_id.to_owned(),
            results,
            bibliography: bibliography.clone(),
            codes,
            format_spec: "plain,0,0,0,1,".into(),
        },
    )?;
    if !resp.ok {
        return Err(IntegrationError::WordBridge(resp.error));
    }
    let succeeded = outcomes.iter().filter(|o| matches!(o, FieldRefreshOutcome::Updated { .. })).count();
    let failed = outcomes.len() - succeeded;
    Ok(WordRefreshReport { succeeded, failed, outcomes, bibliography })
}

/// 解析并渲染单个引文域，失败时返回 `Failed` 而不中止整批。
fn refresh_single_field(
    field_index: usize,
    field: &DocumentFieldSnapshot,
    by_id: &BTreeMap<&str, &PaperSnapshot>,
    style: CitationStyleKind,
    cite_order: &mut Vec<String>,
) -> FieldRefreshOutcome {
    let payload = match parse_citation_field_code(&field.code) {
        Ok(p) => p,
        Err(err) => {
            return FieldRefreshOutcome::Failed {
                field_index,
                reason: err.to_string(),
                fallback_text: field.current_text.clone(),
            };
        }
    };
    match render_citation_cluster(&payload, by_id, style, cite_order) {
        Ok(rendered) => FieldRefreshOutcome::Updated { field_index, rendered },
        Err(reason) => FieldRefreshOutcome::Failed {
            field_index,
            reason,
            fallback_text: field.current_text.clone(),
        },
    }
}

/// 渲染单个引文簇文本并登记首次引用顺序。
fn render_citation_cluster(
    payload: &CitationFieldPayload,
    by_id: &BTreeMap<&str, &PaperSnapshot>,
    style: CitationStyleKind,
    cite_order: &mut Vec<String>,
) -> Result<String, String> {
    if payload.items.is_empty() {
        return Err("引文域不含任何引用条目".into());
    }
    let mut parts = Vec::with_capacity(payload.items.len());
    for item in &payload.items {
        let Some(paper) = by_id.get(item.paper_id.as_str()) else {
            return Err(format!("未找到文献：{}", item.paper_id));
        };
        let number = register_order(cite_order, &item.paper_id);
        parts.push(match style {
            CitationStyleKind::Numeric => number.to_string(),
            CitationStyleKind::AuthorYear => format_author_year(paper, item.suppress_author),
        });
    }
    Ok(match style {
        CitationStyleKind::Numeric => format!("[{}]", parts.join(", ")),
        CitationStyleKind::AuthorYear => format!("({})", parts.join("; ")),
    })
}

/// 登记文献的 1 基首次引用序号。
fn register_order(order: &mut Vec<String>, paper_id: &str) -> usize {
    if let Some(pos) = order.iter().position(|id| id == paper_id) {
        pos + 1
    } else {
        order.push(paper_id.to_owned());
        order.len()
    }
}

/// 格式化单条作者-年份引文片段。
fn format_author_year(paper: &PaperSnapshot, suppress_author: bool) -> String {
    let year = paper.year.map_or_else(|| "n.d.".into(), |y| y.to_string());
    if suppress_author {
        return year;
    }
    let author = paper.authors.first().map(String::as_str).unwrap_or("Anon");
    format!("{author}, {year}")
}

/// 格式化单条参考文献条目。
fn format_bib_entry(index: usize, paper: &PaperSnapshot, style: CitationStyleKind) -> String {
    let authors = if paper.authors.is_empty() { "Anon".into() } else { paper.authors.join(", ") };
    let year = paper.year.map_or_else(|| "n.d.".into(), |y| y.to_string());
    let venue = if paper.venue.is_empty() { String::new() } else { format!(" {}.", paper.venue) };
    match style {
        CitationStyleKind::Numeric => format!("[{index}] {authors}. {}.{} {year}.", paper.title, venue),
        CitationStyleKind::AuthorYear => format!("{authors} ({year}). {}.{}", paper.title, venue),
    }
}

/// 提取 `ADDIN LitBoard.Citation.1 "..."` 中的 JSON 字符串供刷新写回。
fn strip_outer_payload(code: &str) -> String {
    parse_citation_field_code(code)
        .ok()
        .and_then(|p| serde_json::to_string(&p).ok())
        .unwrap_or_default()
}
