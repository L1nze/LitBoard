//! Word 写作服务编排：检测文档、引文格式切换、插入引文、刷新、参考文献表、解除关联与 Zotero 转换。

pub use crate::live_word_transport::{MockWordTransport, PowerShellWordTransport};
use litboard_integrations::{
    CitationFieldPayload, CitationItemPayload, CitationStyleKind, DocumentFieldSnapshot,
    WordBridgeTransport, WordCommand, WordWireResponse, convert_zotero_field_code,
    format_citation_field_code, generate_bibliography_entries, parse_citation_field_code,
    refresh_document_citations,
};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_ui::{WordDocView, WordStyleOption, WordViewState};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Word 文档元数据记录（由 `Info` 命令探测返回）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WordDocInfo {
    /// 文档完整路径或唯一标识。
    pub id: String,
    /// 文档文件名。
    pub name: String,
    /// 是否只读或受保护。
    pub read_only: bool,
}

/// Word 写作服务（封装协议传输、文档选择、引文样式与操作编排）。
pub struct LiveWordService {
    transport: Box<dyn WordBridgeTransport + Send>,
    connected: bool,
    docs: Vec<WordDocInfo>,
    selected_doc_id: String,
    style: WordStyleOption,
    custom_csl_path: String,
    status_text: String,
    is_error: bool,
}

impl LiveWordService {
    /// 使用默认 Windows PowerShell COM 后端创建 Word 写作服务。
    pub fn new_system() -> Self {
        Self::with_transport(Box::new(PowerShellWordTransport))
    }

    /// 使用自定义 `WordBridgeTransport` 创建 Word 写作服务（供单测与集成测试注入 Mock）。
    pub fn with_transport(transport: Box<dyn WordBridgeTransport + Send>) -> Self {
        Self {
            transport, connected: false, docs: Vec::new(), selected_doc_id: String::new(),
            style: WordStyleOption::Gbt7714, custom_csl_path: String::new(),
            status_text: "未连接。打开 Word（2016 及以上桌面版）后点「检测 Word」。".into(),
            is_error: false,
        }
    }

    /// 切换目标文档 ID。
    pub fn select_doc(&mut self, doc_id: String) { self.selected_doc_id = doc_id; }

    /// 切换引文格式。
    pub fn select_style(&mut self, style: WordStyleOption) { self.style = style; }

    /// 设置自定义 CSL 样式路径。
    pub fn set_custom_csl(&mut self, path: String) {
        self.custom_csl_path = path;
        self.style = WordStyleOption::CustomCsl;
        self.set_ok(format!("已载入自定义 CSL：{}", self.custom_csl_path));
    }

    /// 检测当前已打开的 Word 文档列表。
    pub fn detect_documents(&mut self) -> Result<Vec<WordDocInfo>, String> {
        let resp = self.invoke_raw("", WordCommand::Info)?;
        let docs: Vec<WordDocInfo> = serde_json::from_str(&resp.result).unwrap_or_default();
        self.connected = true;
        self.docs = docs.clone();
        if !self.docs.iter().any(|d| d.id == self.selected_doc_id) {
            self.selected_doc_id = self.docs.first().map(|d| d.id.clone()).unwrap_or_default();
        }
        if self.docs.is_empty() {
            self.set_err("已连接 Word，但尚未打开任何文档。".into());
        } else {
            self.set_ok(format!("已连接 Word，检测到 {} 篇打开的文档。", self.docs.len()));
        }
        Ok(docs)
    }

    /// 将选中或多选文献以 `ADDIN LitBoard.Citation.1` 协议插入目标 Word 文档。
    pub fn insert_citations(&mut self, papers: &[PaperSnapshot]) -> Result<String, String> {
        if papers.is_empty() {
            return self.fail("请先在文献列表中选中至少一篇文献。");
        }
        let doc_id = self.ensure_writable_doc()?;
        let items: Vec<CitationItemPayload> = papers
            .iter()
            .map(|p| CitationItemPayload { paper_id: p.id.as_str().to_owned(), ..Default::default() })
            .collect();
        let payload = CitationFieldPayload { version: 1, zotero_citation_id: None, items };
        let payload_json = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
        let rendered = render_inline_preview(papers, self.style);
        self.invoke_raw(&doc_id, WordCommand::Insert { payload_json, rendered_text: rendered.clone() })?;
        let msg = format!("已插入引文 {rendered}（共 {} 篇文献）", papers.len());
        self.set_ok(msg.clone());
        Ok(msg)
    }

    /// 刷新目标文档中全部 LitBoard 引文域与文末参考文献表。
    pub fn refresh_citations(&mut self, ws: &WorkspaceSnapshot) -> Result<String, String> {
        let doc_id = self.ensure_writable_doc()?;
        let fields = self.fetch_fields(&doc_id)?;
        let style = to_protocol_style(self.style);
        let mut adapter = TransportRef(&mut *self.transport);
        let report = refresh_document_citations(&mut adapter, &doc_id, &fields, ws, style)
            .map_err(|e| self.record_err(e.to_string()))?;
        let msg = format!(
            "刷新完成：更新 {} 处引文（跳过 {} 处异常），生成 {} 条参考文献。",
            report.succeeded, report.failed, report.bibliography.len()
        );
        self.set_ok(msg.clone());
        Ok(msg)
    }

    /// 单独生成并插入/更新参考文献表。
    pub fn insert_bibliography(&mut self, ws: &WorkspaceSnapshot) -> Result<String, String> {
        let doc_id = self.ensure_writable_doc()?;
        let fields = self.fetch_fields(&doc_id)?;
        let cited_ids = collect_cited_paper_ids(&fields);
        let entries = generate_bibliography_entries(&cited_ids, ws, to_protocol_style(self.style));
        let count = entries.len();
        self.invoke_raw(&doc_id, WordCommand::Bib { entries, format_spec: "plain,0,0,0,1,".into() })?;
        let msg = format!("已插入/更新参考文献表（共 {count} 条）。");
        self.set_ok(msg.clone());
        Ok(msg)
    }

    /// 解除目标文档所有受管引文域关联并另存纯文本副本。
    pub fn unlink_copy(&mut self) -> Result<String, String> {
        let doc_id = self.ensure_writable_doc()?;
        let resp = self.invoke_raw(&doc_id, WordCommand::Unlink { document_id: doc_id.clone() })?;
        let suffix = if resp.result.is_empty() { "已完成解除关联".into() } else { resp.result };
        let msg = format!("已解除引文关联并保存副本：{suffix}");
        self.set_ok(msg.clone());
        Ok(msg)
    }

    /// 将当前文档中的 `ADDIN ZOTERO_ITEM CSL_CITATION` 域批量转换为 LitBoard 引文域。
    pub fn convert_zotero_document(&mut self, ws: &WorkspaceSnapshot) -> Result<String, String> {
        let doc_id = self.ensure_writable_doc()?;
        let fields = self.fetch_fields(&doc_id)?;
        let (converted, updated_fields) = convert_fields_from_zotero(fields, ws);
        if converted == 0 {
            return self.fail("当前文档未发现可转换的 Zotero 引文域。");
        }
        let mut adapter = TransportRef(&mut *self.transport);
        let report = refresh_document_citations(
            &mut adapter, &doc_id, &updated_fields, ws, to_protocol_style(self.style),
        )
        .map_err(|e| self.record_err(e.to_string()))?;
        let msg = format!("已转换 {converted} 处 Zotero 引文域，并刷新 {} 条参考文献。", report.bibliography.len());
        self.set_ok(msg.clone());
        Ok(msg)
    }

    /// 投射为纯 UI `WordViewState`。
    pub fn to_view_state(&self, open: bool) -> WordViewState {
        WordViewState {
            open, connected: self.connected,
            docs: self.docs.iter().map(|d| WordDocView {
                id: d.id.clone(), name: d.name.clone(), read_only: d.read_only,
            }).collect(),
            selected_doc_id: self.selected_doc_id.clone(),
            style: self.style, custom_csl_path: self.custom_csl_path.clone(),
            status_text: self.status_text.clone(), is_error: self.is_error,
        }
    }

    /// 校验目标文档已选且非只读/受保护。
    fn ensure_writable_doc(&mut self) -> Result<String, String> {
        if self.selected_doc_id.is_empty() {
            return self.fail("请先点击「检测 Word」并选择目标文档。");
        }
        if self.docs.iter().any(|d| d.id == self.selected_doc_id && d.read_only) {
            return self.fail("目标文档处于只读或受保护状态，已拒绝写入；请先在 Word 中启用编辑或另存为。");
        }
        Ok(self.selected_doc_id.clone())
    }

    /// 读取目标文档中的全部 LitBoard / Zotero 引文域。
    fn fetch_fields(&mut self, doc_id: &str) -> Result<Vec<DocumentFieldSnapshot>, String> {
        let resp = self.invoke_raw(doc_id, WordCommand::Fields { document_id: doc_id.to_owned() })?;
        let raw: Vec<(String, String)> = serde_json::from_str(&resp.result).unwrap_or_default();
        Ok(raw.into_iter().map(|(code, current_text)| DocumentFieldSnapshot { code, current_text }).collect())
    }

    /// 发送协议命令并将错误转换为友好中文提示。
    fn invoke_raw(&mut self, doc_id: &str, cmd: WordCommand) -> Result<WordWireResponse, String> {
        let resp = self.transport.invoke(doc_id, cmd).map_err(|e| self.record_err(e.to_string()))?;
        if !resp.ok {
            return Err(self.record_err(friendly_word_error(&resp.error)));
        }
        Ok(resp)
    }

    fn set_ok(&mut self, msg: String) { self.status_text = msg; self.is_error = false; }
    fn set_err(&mut self, msg: String) { self.status_text = msg; self.is_error = true; }
    fn record_err(&mut self, msg: String) -> String { self.set_err(msg.clone()); msg }
    fn fail<T>(&mut self, msg: &str) -> Result<T, String> { Err(self.record_err(msg.to_owned())) }
}

/// 批量转换文档快照中的 Zotero 引文域为 LitBoard 域。
fn convert_fields_from_zotero(
    fields: Vec<DocumentFieldSnapshot>, ws: &WorkspaceSnapshot,
) -> (usize, Vec<DocumentFieldSnapshot>) {
    let zmap: BTreeMap<&str, String> = ws.papers.iter()
        .filter(|p| p.deleted_at.is_none() && !p.zotero_key.is_empty())
        .map(|p| (p.zotero_key.as_str(), p.id.as_str().to_owned()))
        .collect();
    let mut converted = 0usize;
    let mut out = Vec::with_capacity(fields.len());
    for f in fields {
        if let Ok(payload) = convert_zotero_field_code(&f.code, |k| zmap.get(k).cloned())
            && let Ok(code) = format_citation_field_code(&payload)
        {
            converted += 1;
            out.push(DocumentFieldSnapshot { code, current_text: f.current_text });
        } else {
            out.push(f);
        }
    }
    (converted, out)
}

/// 将 UI 引文格式映射为协议排版制式。
fn to_protocol_style(style: WordStyleOption) -> CitationStyleKind {
    match style {
        WordStyleOption::Gbt7714 | WordStyleOption::Ieee => CitationStyleKind::Numeric,
        WordStyleOption::Apa7 | WordStyleOption::Mla9 | WordStyleOption::CustomCsl => CitationStyleKind::AuthorYear,
    }
}

/// 生成插入光标时的即显引文预览文本。
fn render_inline_preview(papers: &[PaperSnapshot], style: WordStyleOption) -> String {
    match to_protocol_style(style) {
        CitationStyleKind::Numeric => format!("[{}]", (1..=papers.len()).map(|i| i.to_string()).collect::<Vec<_>>().join(", ")),
        CitationStyleKind::AuthorYear => {
            let items: Vec<String> = papers.iter().map(|p| {
                let author = p.authors.first().map(String::as_str).unwrap_or("Anon");
                let yr = p.year.map_or_else(|| "n.d.".into(), |y| y.to_string());
                format!("{author}, {yr}")
            }).collect();
            format!("({})", items.join("; "))
        }
    }
}

/// 从引文域列表按首次出现顺序提取文献 ID。
fn collect_cited_paper_ids(fields: &[DocumentFieldSnapshot]) -> Vec<String> {
    let mut ids = Vec::new();
    for f in fields {
        if let Ok(payload) = parse_citation_field_code(&f.code) {
            for item in payload.items {
                if !item.paper_id.is_empty() && !ids.contains(&item.paper_id) {
                    ids.push(item.paper_id);
                }
            }
        }
    }
    ids
}

/// 桥接 `dyn WordBridgeTransport` 以满足泛型 `Sized` 约束。
struct TransportRef<'a>(&'a mut (dyn WordBridgeTransport + Send));

impl WordBridgeTransport for TransportRef<'_> {
    fn invoke(
        &mut self, document_id: &str, command: WordCommand,
    ) -> Result<WordWireResponse, litboard_integrations::IntegrationError> {
        self.0.invoke(document_id, command)
    }
}

/// 将底层 COM/协议错误码转换为易懂中文引导提示。
pub(crate) fn friendly_word_error(raw: &str) -> String {
    if raw.contains("WORD_NOT_RUNNING") {
        "未检测到运行中的 Microsoft Word（请先打开 Word 桌面版文档后再试）。".into()
    } else if raw.contains("DOC_READONLY") {
        "文档处于只读或受保护视图，无法修改；请先点击「启用编辑」或另存为副本。".into()
    } else if raw.contains("DOC_NOT_FOUND") {
        "目标文档已关闭或未找到，请点击「检测 Word」刷新列表。".into()
    } else {
        raw.to_owned()
    }
}
