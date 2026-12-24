//! Word 写作服务编排：检测文档、在线 CSL 样式获取与缓存、按文档记忆格式、RTF 引文插入/刷新与 Zotero 转换。

pub use crate::live_word_transport::{MockWordTransport, PowerShellWordTransport};
use crate::live_word_transport::friendly_word_error;
#[path = "citation_style_source.rs"]
mod csl_source;
use csl_source::CslSource;
pub(crate) use csl_source::StyleSelection;
#[path = "word_render.rs"]
mod render;
#[path = "word_zotero.rs"]
mod zotero;
#[path = "word_file_ops.rs"]
mod files;
pub use files::WordFileDialog;
pub(crate) use files::PendingWordCopy;
use files::conversion_status;
use litboard_citation::{CslCitationFormat, CslCite, CslStyle, html_or_csl_to_rtf, render_csl_document};
use litboard_integrations::{
    CitationFieldPayload, CitationItemPayload, DocumentFieldSnapshot, WordBridgeTransport,
    WordCommand, WordWireResponse,
};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_net::UrlPolicy;
use litboard_ui::{WordDocView, WordStyleOption, WordViewState};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Word 文档元数据记录（由 `Info` 命令探测返回）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WordDocInfo {
    #[doc = "文档完整路径或唯一标识。"] pub id: String,
    #[doc = "文档文件名。"] pub name: String,
    #[doc = "是否只读或受保护。"] pub read_only: bool,
}

/// Word 写作服务（封装协议传输、在线 CSL 拉取缓存、RTF 引文渲染与操作编排）。
pub struct LiveWordService {
    transport: Box<dyn WordBridgeTransport + Send>,
    pub(crate) csl_source: CslSource,
    connected: bool,
    docs: Vec<WordDocInfo>,
    selected_doc_id: String,
    style: StyleSelection,
    style_error: Option<String>,
    status_text: String,
    online_csl_status: String,
    is_error: bool,
    pub(crate) pending_copy: Option<PendingWordCopy>,
}

impl LiveWordService {
    /// 创建默认 COM 服务及本地样式来源。
    pub fn new_system(config_dir: Option<&Path>) -> Self {
        let mut service = Self::with_transport(Box::new(PowerShellWordTransport));
        service.csl_source = CslSource::new(config_dir.map(Path::to_path_buf));
        service
    }

    /// 使用指定传输创建 Word 写作服务。
    pub fn with_transport(transport: Box<dyn WordBridgeTransport + Send>) -> Self {
        Self {
            transport, csl_source: CslSource::new(None), connected: false, docs: Vec::new(),
            selected_doc_id: String::new(), style: StyleSelection::builtin(WordStyleOption::Gbt7714),
            style_error: None,
            status_text: "未连接。打开 Word（2016 及以上桌面版）后点「检测 Word」。".into(),
            online_csl_status: String::new(), is_error: false, pending_copy: None,
        }
    }

    /// 绑定本地配置与 CSL 缓存目录。
    pub fn set_config_dir(&mut self, dir: PathBuf) { self.csl_source.set_config_dir(dir); }

    /// 绑定离线回环测试样式源。
    pub fn set_csl_fetch_override(&mut self, base_url: String, policy: UrlPolicy) {
        self.csl_source.set_test_source(base_url, policy);
    }

    /// 返回当前选中的目标文档标识。
    pub fn selected_doc_id(&self) -> &str { &self.selected_doc_id }

    /// 切换目标文档 ID。
    pub fn select_doc(&mut self, doc_id: String) { self.selected_doc_id = doc_id; }

    /// 切换已嵌入的 CSL 引文格式。
    pub fn select_style(&mut self, style: WordStyleOption) {
        if style != WordStyleOption::CustomCsl {
            self.apply_choice(StyleSelection::builtin(style));
        }
    }

    /// 返回可持久化的样式完整键。
    pub fn current_style_key(&self) -> String { self.style.key.clone() }

    /// 离线恢复当前文档的已保存样式。
    pub fn apply_style_key(&mut self, key: &str) {
        if self.style.key == key && self.style_error.is_none() { return; }
        match self.csl_source.load(key) {
            Ok(choice) => self.apply_choice(choice),
            Err(error) => {
                let message = format!("载入 CSL 失败：{error}");
                self.style = StyleSelection { key: key.into(), path: String::new(), style: CslStyle::default() };
                self.style_error = Some(message.clone());
                self.online_csl_status = message;
            }
        }
    }

    /// 应用已验证的样式并清除样式错误。
    pub(crate) fn apply_choice(&mut self, choice: StyleSelection) {
        self.style = choice;
        self.style_error = None;
        self.online_csl_status.clear();
    }

    /// 导入用户选择的本地样式。
    pub fn set_custom_csl(&mut self, path: String) {
        match self.csl_source.import(Path::new(&path)) {
            Ok(choice) => {
                let title = choice.style.title.clone();
                self.apply_choice(choice);
                self.set_ok(format!("已载入自定义 CSL：{title}"));
            }
            Err(error) => self.set_err(format!("载入 CSL 失败：{error}")),
        }
    }

    /// 显式从官方样式源获取并启用 CSL。
    pub fn fetch_online_csl_style(&mut self, id: &str) -> Result<String, String> {
        let choice = self.csl_source.fetch(id)?;
        let message = format!("已获取并缓存 CSL 样式「{}」", choice.style.title);
        self.apply_choice(choice);
        self.online_csl_status.clone_from(&message);
        self.set_ok(message.clone());
        Ok(message)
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
        if self.docs.is_empty() { self.set_err("已连接 Word，但尚未打开任何文档。".into()); }
        else { self.set_ok(format!("已连接 Word，检测到 {} 篇打开的文档。", self.docs.len())); }
        Ok(docs)
    }

    /// 插入并重新计算全文引文。
    pub fn insert_citations(&mut self, papers: &[PaperSnapshot], ws: &WorkspaceSnapshot) -> Result<String, String> {
        if papers.is_empty() { return self.fail("请先勾选或选中至少一篇文献。"); }
        let doc_id = self.ensure_writable_doc()?;
        let style = self.active_word_style()?;
        let items = papers.iter().map(|paper| CitationItemPayload {
            paper_id: paper.id.as_str().to_owned(), ..Default::default()
        }).collect();
        let payload = CitationFieldPayload { version: 1, zotero_citation_id: None, items };
        let payload_json = serde_json::to_string(&payload).map_err(|e| self.record_err(e.to_string()))?;
        let clusters = [papers.iter().map(CslCite::new).collect()];
        let preview = render_csl_document(&style, &clusters)
            .map_err(|e| self.record_err(e))?.citations.into_iter().next().unwrap_or_default();
        let rendered_text = html_or_csl_to_rtf(&preview);
        self.invoke_raw(&doc_id, WordCommand::Insert { payload_json, rendered_text })?;
        if let Err(error) = self.refresh_document(&doc_id, ws) {
            return self.fail(&format!("引文已插入，全文刷新失败：{error}"));
        }
        let preview = if style.format == CslCitationFormat::AuthorDate {
            crate::tools_bridge::citation_plain_text(&preview)
        } else { String::new() };
        let msg = format!("已插入引文{preview}（共 {} 篇文献），并刷新全文。", papers.len());
        self.set_ok(msg.clone());
        Ok(msg)
    }

    /// 刷新整篇目标文档。
    pub fn refresh_citations(&mut self, ws: &WorkspaceSnapshot) -> Result<String, String> {
        let doc_id = self.ensure_writable_doc()?;
        let msg = self.refresh_document(&doc_id, ws)?;
        self.set_ok(msg.clone());
        Ok(msg)
    }

    /// 核对引文快照后写回引文和书目。
    fn refresh_document(&mut self, doc_id: &str, ws: &WorkspaceSnapshot) -> Result<String, String> {
        let fields = self.fetch_fields(doc_id)?;
        let style = self.active_word_style()?;
        let rendered = render::render_document(&fields, ws, &style).map_err(|e| self.record_err(e))?;
        let (updated, bibliography) = (rendered.updated, rendered.bibliography.len());
        let cmd = WordCommand::Apply {
            document_id: doc_id.to_owned(), results: rendered.results, bibliography: rendered.bibliography,
            codes: rendered.codes, format_spec: rendered.format_spec,
        };
        let result = self.transport.invoke_checked(doc_id, cmd, &fields);
        self.check_response(result)?;
        Ok(format!("刷新完成：更新 {updated} 处引文（跳过 {} 处异常），生成 {bibliography} 条参考文献。", fields.len() - updated))
    }

    /// 按当前样式插入或更新书目。
    pub fn insert_bibliography(&mut self, ws: &WorkspaceSnapshot) -> Result<String, String> {
        let doc_id = self.ensure_writable_doc()?;
        let fields = self.fetch_fields(&doc_id)?;
        let style = self.active_word_style()?;
        let rendered = render::render_document(&fields, ws, &style).map_err(|e| self.record_err(e))?;
        let count = rendered.bibliography.len();
        if count == 0 { return self.fail("没有可用于书目的引文，请先插入库内文献。"); }
        let cmd = WordCommand::Bib { entries: rendered.bibliography, format_spec: rendered.format_spec };
        let result = self.transport.invoke_checked(&doc_id, cmd, &fields);
        self.check_response(result)?;
        let msg = format!("已插入/更新参考文献表（共 {count} 条）。");
        self.set_ok(msg.clone());
        Ok(msg)
    }

    /// 只转换指定 DOCX 的新副本。
    pub fn convert_zotero_document(&mut self, source: &Path, target: &Path, ws: &WorkspaceSnapshot) -> Result<String, String> {
        let report = zotero::convert_copy(source, target, ws).map_err(|e| self.record_err(e))?;
        let msg = conversion_status(target, report);
        self.set_ok(msg.clone());
        Ok(msg)
    }

    /// 投影视图并保留本地草稿和勾选。
    pub fn to_view_state(&self, prev: &WordViewState) -> WordViewState {
        WordViewState {
            open: prev.open, connected: self.connected,
            docs: self.docs.iter().map(|d| WordDocView { id: d.id.clone(), name: d.name.clone(), read_only: d.read_only }).collect(),
            selected_doc_id: self.selected_doc_id.clone(), style: self.style.option(), style_key: self.style.key.clone(),
            custom_csl_path: self.style.path.clone(),
            status_text: self.status_text.clone(), is_error: self.is_error,
            online_csl_id_draft: prev.online_csl_id_draft.clone(), online_csl_status: self.online_csl_status.clone(),
            cite_picker_filter: prev.cite_picker_filter.clone(), cite_picker_selected: prev.cite_picker_selected.clone(),
            cite_picker_rows: prev.cite_picker_rows.clone(), cite_picker_hint: prev.cite_picker_hint.clone(),
        }
    }

    /// 返回当前文档或全局已选择的 CSL。
    pub(crate) fn effective_csl_style(&self) -> CslStyle { self.style.style.clone() }

    /// 拒绝用其他样式覆盖失效样式的引文。
    fn active_word_style(&mut self) -> Result<CslStyle, String> {
        if let Some(error) = self.style_error.clone() { return Err(self.record_err(error)); }
        Ok(self.effective_csl_style())
    }

    /// 校验目标文档已选且非只读/受保护。
    pub(crate) fn ensure_writable_doc(&mut self) -> Result<String, String> {
        let Some(doc) = self.docs.iter().find(|d| d.id == self.selected_doc_id) else {
            return self.fail("请先点击「检测 Word」并选择目标文档。");
        };
        if doc.read_only {
            return self.fail("目标文档处于只读或受保护状态，已拒绝写入；请先在 Word 中启用编辑或另存为。");
        }
        Ok(self.selected_doc_id.clone())
    }

    /// 读取目标文档中的全部 LitBoard / Zotero 引文域。
    fn fetch_fields(&mut self, doc_id: &str) -> Result<Vec<DocumentFieldSnapshot>, String> {
        let resp = self.invoke_raw(doc_id, WordCommand::Fields { document_id: doc_id.to_owned() })?;
        let raw: Vec<(String, String)> = serde_json::from_str(&resp.result)
            .map_err(|e| self.record_err(format!("无法读取 Word 引文快照：{e}")))?;
        Ok(raw.into_iter().map(|(code, current_text)| DocumentFieldSnapshot { code, current_text }).collect())
    }

    /// 发送协议命令并将错误转换为友好中文提示。
    fn invoke_raw(&mut self, doc_id: &str, cmd: WordCommand) -> Result<WordWireResponse, String> {
        let result = self.transport.invoke(doc_id, cmd);
        self.check_response(result)
    }

    /// 转换 Word 传输或执行错误。
    fn check_response(&mut self, result: Result<WordWireResponse, litboard_integrations::IntegrationError>) -> Result<WordWireResponse, String> {
        let resp = result.map_err(|e| self.record_err(friendly_word_error(&e.to_string())))?;
        if !resp.ok { return Err(self.record_err(friendly_word_error(&resp.error))); }
        Ok(resp)
    }

    /// 记录写作面板成功状态。
    pub(crate) fn set_ok(&mut self, msg: String) { self.status_text = msg; self.is_error = false; }
    /// 记录写作面板错误。
    pub(crate) fn set_err(&mut self, msg: String) { self.status_text = msg; self.is_error = true; }
    fn record_err(&mut self, msg: String) -> String { self.set_err(msg.clone()); msg }
    fn fail<T>(&mut self, msg: &str) -> Result<T, String> { Err(self.record_err(msg.to_owned())) }
}
