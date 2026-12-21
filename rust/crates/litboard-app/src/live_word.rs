//! Word 写作服务编排：检测文档、在线 CSL 样式获取与缓存、按文档记忆格式、RTF 引文插入/刷新与 Zotero 转换。

pub use crate::live_word_transport::{MockWordTransport, PowerShellWordTransport};
use crate::cred_vault::atomic_write_bytes;
use crate::live_word_transport::{fetch_csl_http, friendly_word_error, sanitize_csl_style_id};
use litboard_citation::{
    CslStyle, format_csl_bibliography_rtf, format_csl_citation, format_csl_citation_rtf,
    parse_csl_xml, preset_csl_style,
};
use litboard_integrations::{
    CitationFieldPayload, CitationItemPayload, DocumentFieldSnapshot, WordBridgeTransport,
    WordCommand, WordWireResponse, convert_zotero_field_code, format_citation_field_code,
    parse_citation_field_code,
};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_net::{UrlPolicy, validate_url};
use litboard_ui::{WordDocView, WordStyleOption, WordViewState};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const DEFAULT_ZOTERO_CSL_BASE: &str = "https://www.zotero.org/styles";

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
    config_dir: Option<PathBuf>,
    csl_base_url: String,
    csl_url_policy: UrlPolicy,
    connected: bool,
    docs: Vec<WordDocInfo>,
    selected_doc_id: String,
    style: WordStyleOption,
    custom_csl_path: String,
    active_csl: Option<CslStyle>,
    status_text: String,
    online_csl_status: String,
    is_error: bool,
}

impl LiveWordService {
    /// 使用默认 Windows PowerShell COM 后端与可选配置目录创建 Word 写作服务。
    pub fn new_system(config_dir: Option<&Path>) -> Self {
        let mut s = Self::with_transport(Box::new(PowerShellWordTransport));
        s.config_dir = config_dir.map(Path::to_path_buf);
        s
    }

    /// 使用自定义 `WordBridgeTransport` 创建 Word 写作服务（供单测与集成测试注入 Mock）。
    pub fn with_transport(transport: Box<dyn WordBridgeTransport + Send>) -> Self {
        Self {
            transport, config_dir: None, csl_base_url: DEFAULT_ZOTERO_CSL_BASE.into(),
            csl_url_policy: UrlPolicy::PublicHttpsOnly, connected: false, docs: Vec::new(),
            selected_doc_id: String::new(), style: WordStyleOption::Gbt7714,
            custom_csl_path: String::new(), active_csl: None,
            status_text: "未连接。打开 Word（2016 及以上桌面版）后点「检测 Word」。".into(),
            online_csl_status: String::new(), is_error: false,
        }
    }

    /// 绑定配置目录（用于缓存 `<config_dir>/csl-styles/<id>.csl`）。
    pub fn set_config_dir(&mut self, dir: PathBuf) { self.config_dir = Some(dir); }

    /// 覆盖在线 CSL 样式拉取基址与 URL 安全策略（供离线 `127.0.0.1` 测试桩使用）。
    pub fn set_csl_fetch_override(&mut self, base_url: String, policy: UrlPolicy) {
        self.csl_base_url = base_url;
        self.csl_url_policy = policy;
    }

    /// 返回当前选中的目标文档标识。
    pub fn selected_doc_id(&self) -> &str { &self.selected_doc_id }

    /// 切换目标文档 ID。
    pub fn select_doc(&mut self, doc_id: String) { self.selected_doc_id = doc_id; }

    /// 切换引文格式。
    pub fn select_style(&mut self, style: WordStyleOption) {
        self.style = style;
        if style != WordStyleOption::CustomCsl { self.active_csl = None; }
    }

    /// 导出用于 `AppSettings::word_doc_styles` 持久化的当前样式键。
    pub fn current_style_key(&self) -> String {
        match self.style {
            WordStyleOption::Apa7 => "apa".into(), WordStyleOption::Gbt7714 => "gbt7714".into(),
            WordStyleOption::Mla9 => "mla".into(), WordStyleOption::Ieee => "ieee".into(),
            WordStyleOption::CustomCsl => format!("custom:{}", self.custom_csl_path),
        }
    }

    /// 按持久化样式键恢复文档对应的引文格式。
    pub fn apply_style_key(&mut self, key: &str) {
        if let Some(path) = key.strip_prefix("custom:") { self.set_custom_csl(path.to_owned()); return; }
        self.select_style(match key {
            "apa" => WordStyleOption::Apa7, "mla" => WordStyleOption::Mla9,
            "ieee" => WordStyleOption::Ieee, _ => WordStyleOption::Gbt7714,
        });
    }

    /// 设置并解析本地自定义 CSL 样式路径。
    pub fn set_custom_csl(&mut self, path: String) {
        self.custom_csl_path = path.clone();
        self.style = WordStyleOption::CustomCsl;
        self.active_csl = fs::read_to_string(&path).ok().and_then(|x| parse_csl_xml(&x).ok());
        let label = self.active_csl.as_ref().map(|c| c.title.as_str()).filter(|t| !t.is_empty()).unwrap_or(&self.custom_csl_path);
        self.set_ok(format!("已载入自定义 CSL：{label}"));
    }

    /// 从 Zotero 在线样式库获取 `.csl` 文件（防 SSRF 校验 + 本地 `<config_dir>/csl-styles/<id>.csl` 缓存）。
    pub fn fetch_online_csl_style(&mut self, raw_id: &str) -> Result<String, String> {
        let style_id = sanitize_csl_style_id(raw_id)?;
        let cache_dir = self.config_dir.clone().unwrap_or_else(|| std::env::temp_dir().join("litboard-csl-cache")).join("csl-styles");
        let cache_path = cache_dir.join(format!("{style_id}.csl"));
        let xml = if let Ok(cached) = fs::read_to_string(&cache_path) && parse_csl_xml(&cached).is_ok() {
            cached
        } else {
            let url = format!("{}/{style_id}", self.csl_base_url.trim_end_matches('/'));
            validate_url(&url, self.csl_url_policy).map_err(|e| format!("CSL 地址安全校验未通过：{e}"))?;
            let xml = fetch_csl_http(&url)?;
            let _ = parse_csl_xml(&xml)?;
            atomic_write_bytes(&cache_path, xml.as_bytes())?;
            xml
        };
        let parsed = parse_csl_xml(&xml)?;
        let title = if parsed.title.is_empty() { style_id.clone() } else { parsed.title.clone() };
        self.active_csl = Some(parsed);
        self.style = WordStyleOption::CustomCsl;
        self.custom_csl_path = cache_path.to_string_lossy().into_owned();
        let msg = format!("已获取并缓存 CSL 样式「{title}」（{style_id}）");
        self.online_csl_status = msg.clone();
        self.set_ok(msg.clone());
        Ok(msg)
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

    /// 将选中或多选文献以 `ADDIN LitBoard.Citation.1` 与 RTF 富文本插入目标 Word 文档。
    pub fn insert_citations(&mut self, papers: &[PaperSnapshot]) -> Result<String, String> {
        if papers.is_empty() { return self.fail("请先勾选或选中至少一篇文献。"); }
        let doc_id = self.ensure_writable_doc()?;
        let items = papers.iter().map(|p| CitationItemPayload { paper_id: p.id.as_str().to_owned(), ..Default::default() }).collect();
        let payload_json = serde_json::to_string(&CitationFieldPayload { version: 1, zotero_citation_id: None, items }).map_err(|e| e.to_string())?;
        let csl = self.effective_csl_style();
        let refs: Vec<&PaperSnapshot> = papers.iter().collect();
        let nums: Vec<usize> = (1..=papers.len()).collect();
        let preview = format_csl_citation(&csl, &refs, &nums).replace("<sup>", "").replace("</sup>", "");
        let rendered_text = format_csl_citation_rtf(&csl, &refs, &nums);
        self.invoke_raw(&doc_id, WordCommand::Insert { payload_json, rendered_text })?;
        let msg = format!("已插入引文 {preview}（共 {} 篇文献）", papers.len());
        self.set_ok(msg.clone());
        Ok(msg)
    }

    /// 刷新目标文档中全部 LitBoard 引文域与文末参考文献表（均输出 RTF 富文本）。
    pub fn refresh_citations(&mut self, ws: &WorkspaceSnapshot) -> Result<String, String> {
        let doc_id = self.ensure_writable_doc()?;
        let fields = self.fetch_fields(&doc_id)?;
        let (results, bibliography, codes, ok_n, fail_n) = build_rtf_refresh_payload(&fields, ws, &self.effective_csl_style());
        self.invoke_raw(&doc_id, WordCommand::Apply {
            document_id: doc_id.clone(), results, bibliography: bibliography.clone(), codes, format_spec: "rtf,0,0,0,1,".into(),
        })?;
        let msg = format!("刷新完成：更新 {ok_n} 处引文（跳过 {fail_n} 处异常），生成 {} 条 RTF 参考文献。", bibliography.len());
        self.set_ok(msg.clone());
        Ok(msg)
    }

    /// 单独生成并插入/更新 RTF 格式参考文献表。
    pub fn insert_bibliography(&mut self, ws: &WorkspaceSnapshot) -> Result<String, String> {
        let doc_id = self.ensure_writable_doc()?;
        let fields = self.fetch_fields(&doc_id)?;
        let entries = format_csl_bibliography_rtf(&self.effective_csl_style(), &collect_cited_papers(&fields, ws));
        let count = entries.len();
        self.invoke_raw(&doc_id, WordCommand::Bib { entries, format_spec: "rtf,0,0,0,1,".into() })?;
        let msg = format!("已插入/更新参考文献表（共 {count} 条）。");
        self.set_ok(msg.clone());
        Ok(msg)
    }

    /// 解除目标文档所有受管引文域关联并另存纯文本副本。
    pub fn unlink_copy(&mut self) -> Result<String, String> {
        let doc_id = self.ensure_writable_doc()?;
        let resp = self.invoke_raw(&doc_id, WordCommand::Unlink { document_id: doc_id.clone() })?;
        let msg = format!("已解除引文关联并保存副本：{}", if resp.result.is_empty() { "已完成解除关联" } else { &resp.result });
        self.set_ok(msg.clone());
        Ok(msg)
    }

    /// 将当前文档中的 `ADDIN ZOTERO_ITEM CSL_CITATION` 域批量转换为 LitBoard 引文域并刷新。
    pub fn convert_zotero_document(&mut self, ws: &WorkspaceSnapshot) -> Result<String, String> {
        let doc_id = self.ensure_writable_doc()?;
        let (converted, updated_fields) = convert_fields_from_zotero(self.fetch_fields(&doc_id)?, ws);
        if converted == 0 { return self.fail("当前文档未发现可转换的 Zotero 引文域。"); }
        let (results, bibliography, codes, _, _) = build_rtf_refresh_payload(&updated_fields, ws, &self.effective_csl_style());
        self.invoke_raw(&doc_id, WordCommand::Apply {
            document_id: doc_id.clone(), results, bibliography: bibliography.clone(), codes, format_spec: "rtf,0,0,0,1,".into(),
        })?;
        let msg = format!("已转换 {converted} 处 Zotero 引文域，并刷新 {} 条参考文献。", bibliography.len());
        self.set_ok(msg.clone());
        Ok(msg)
    }

    /// 投射为纯 UI `WordViewState`（保留弹窗本地输入草稿与多选勾选态）。
    pub fn to_view_state(&self, prev: &WordViewState) -> WordViewState {
        WordViewState {
            open: prev.open, connected: self.connected,
            docs: self.docs.iter().map(|d| WordDocView { id: d.id.clone(), name: d.name.clone(), read_only: d.read_only }).collect(),
            selected_doc_id: self.selected_doc_id.clone(), style: self.style, custom_csl_path: self.custom_csl_path.clone(),
            status_text: self.status_text.clone(), is_error: self.is_error,
            online_csl_id_draft: prev.online_csl_id_draft.clone(), online_csl_status: self.online_csl_status.clone(),
            cite_picker_filter: prev.cite_picker_filter.clone(), cite_picker_selected: prev.cite_picker_selected.clone(),
        }
    }

    /// 返回当前生效的 `CslStyle`（自定义/在线解析优先，否则按内置样式构造）。
    fn effective_csl_style(&self) -> CslStyle {
        if self.style == WordStyleOption::CustomCsl && let Some(c) = &self.active_csl { return c.clone(); }
        preset_csl_style(match self.style { WordStyleOption::Gbt7714 => "gbt7714", WordStyleOption::Ieee => "ieee", _ => "apa" })
    }

    /// 校验目标文档已选且非只读/受保护。
    fn ensure_writable_doc(&mut self) -> Result<String, String> {
        if self.selected_doc_id.is_empty() { return self.fail("请先点击「检测 Word」并选择目标文档。"); }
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
        if !resp.ok { return Err(self.record_err(friendly_word_error(&resp.error))); }
        Ok(resp)
    }

    fn set_ok(&mut self, msg: String) { self.status_text = msg; self.is_error = false; }
    fn set_err(&mut self, msg: String) { self.status_text = msg; self.is_error = true; }
    fn record_err(&mut self, msg: String) -> String { self.set_err(msg.clone()); msg }
    fn fail<T>(&mut self, msg: &str) -> Result<T, String> { Err(self.record_err(msg.to_owned())) }
}

/// 将文档引文域按 CSL 规则批量渲染为 RTF 引文结果、参考文献与回写域指令。
fn build_rtf_refresh_payload(
    fields: &[DocumentFieldSnapshot], ws: &WorkspaceSnapshot, csl: &CslStyle,
) -> (Vec<String>, Vec<String>, Vec<String>, usize, usize) {
    let (mut order, mut results, mut codes, mut ok_n, mut fail_n) = (Vec::new(), Vec::new(), Vec::new(), 0, 0);
    for f in fields {
        let Ok(payload) = parse_citation_field_code(&f.code) else { fail_n += 1; continue; };
        let (mut papers, mut nums) = (Vec::new(), Vec::new());
        for item in &payload.items {
            if let Some(p) = ws.papers.iter().find(|p| p.id.as_str() == item.paper_id) {
                let pos = order.iter().position(|id| id == &item.paper_id).unwrap_or_else(|| { order.push(item.paper_id.clone()); order.len() - 1 });
                papers.push(p); nums.push(pos + 1);
            }
        }
        results.push(format_csl_citation_rtf(csl, &papers, &nums));
        codes.push(serde_json::to_string(&payload).unwrap_or_default());
        ok_n += 1;
    }
    let bib_papers: Vec<&PaperSnapshot> = order.iter().filter_map(|id| ws.papers.iter().find(|p| p.id.as_str() == id)).collect();
    (results, format_csl_bibliography_rtf(csl, &bib_papers), codes, ok_n, fail_n)
}

/// 按首次出现顺序从引文域提取文献引用切片。
fn collect_cited_papers<'a>(fields: &[DocumentFieldSnapshot], ws: &'a WorkspaceSnapshot) -> Vec<&'a PaperSnapshot> {
    let mut out = Vec::new();
    for f in fields {
        if let Ok(payload) = parse_citation_field_code(&f.code) {
            for item in payload.items {
                if let Some(p) = ws.papers.iter().find(|p| p.id.as_str() == item.paper_id) && !out.iter().any(|x: &&PaperSnapshot| x.id == p.id) { out.push(p); }
            }
        }
    }
    out
}

/// 批量转换文档快照中的 Zotero 引文域为 LitBoard 域。
fn convert_fields_from_zotero(fields: Vec<DocumentFieldSnapshot>, ws: &WorkspaceSnapshot) -> (usize, Vec<DocumentFieldSnapshot>) {
    let zmap: BTreeMap<&str, String> = ws.papers.iter().filter(|p| p.deleted_at.is_none() && !p.zotero_key.is_empty())
        .map(|p| (p.zotero_key.as_str(), p.id.as_str().to_owned())).collect();
    let mut converted = 0usize;
    let out = fields.into_iter().map(|f| {
        if let Ok(payload) = convert_zotero_field_code(&f.code, |k| zmap.get(k).cloned()) && let Ok(code) = format_citation_field_code(&payload) {
            converted += 1; DocumentFieldSnapshot { code, current_text: f.current_text }
        } else { f }
    }).collect();
    (converted, out)
}
