//! Elsevier 调研摘要工具：固定权限、显式选择和逐条结果回执。

#[path = "elsevier_http.rs"]
mod http;
#[path = "elsevier_receipt.rs"]
mod receipt;

use crate::{AgentError, ResearchToolDeps, ToolDefinition, ToolExecutionContext, ToolRegistry, permissions::ToolSecurityPolicy};
use litboard_net::{CancelToken, HttpClient};
use litboard_research::{SharedResearchDb, abstract_store::AbstractTarget};
use serde_json::{Value, json};
use std::{sync::Arc, time::{Instant, Duration}};

const NAME: &str = "fetch_elsevier_abstracts";
const HELP: &str = "按逗号分隔的 DOI 或 work_id（最多25项）请求 Elsevier 官方摘要。默认 update_library=true，overwrite=false，仅回填现存调研库题录的摘要、来源和 FTS；保留已有摘要。update_library=false 时仅读取，仍按工具权限审批。返回逐项抓取、保存和冲突状态；长文本显式标记截断，可缩小批次读取。需设置 Elsevier API Key。";

/// 模型可见的原版参数契约。
pub fn definition() -> ToolDefinition {
    ToolDefinition { name: NAME.into(), description: HELP.into(), parameters: json!({
        "type":"object", "required":["query"], "additionalProperties":false,
        "properties":{
            "query":{"type":"string","maxLength":2000},
            "input_type":{"type":"string","default":"doi","enum":["doi","work_id","dois","work_ids","id","ids"]},
            "update_library":{"type":"boolean","default":true},
            "overwrite":{"type":"boolean","default":false}
        }
    }) }
}

/// 由中央调研工具注册入口提供独立调研库及注入的 HTTP 传输。
pub fn register(reg: &mut ToolRegistry, deps: &ResearchToolDeps) {
    let source = Source { db: deps.research_db.clone(), http: deps.http.clone(), key: deps.discovery.scopus_api_key().trim().to_owned() };
    let policy = ToolSecurityPolicy { is_write: true, is_network: true, is_sensitive: true };
    reg.register_approved_context_tool(NAME, HELP, policy, move |args, ctx| source.execute(args, ctx));
}

struct Source { db: Arc<SharedResearchDb>, http: Arc<dyn HttpClient>, key: String }
struct Options<'a> { values: Vec<&'a str>, by_id: bool, update: bool, overwrite: bool }

impl Source {
    /// 校验批量摘要请求，逐项执行并汇总回执。
    fn execute(&self, args: &Value, ctx: &mut ToolExecutionContext<'_>) -> Result<Value, AgentError> {
        let options = parse_options(args)?;
        if self.key.is_empty() { return Err(invalid("请在设置中配置 Elsevier API Key")); }
        let deadline = Instant::now() + Duration::from_secs(240);
        let mut rows = Vec::with_capacity(options.values.len());
        for value in &options.values {
            let mut row = receipt::Row::new(http::redact((*value).into(), &self.key));
            self.process(value, &options, &mut row, ctx.cancel, deadline);
            rows.push(row);
        }
        Ok(receipt::report(rows, options.update))
    }

    /// 抓取单篇摘要，按请求选项写入调研库。
    fn process(&self, value: &str, options: &Options<'_>, row: &mut receipt::Row, cancel: &CancelToken, deadline: Instant) {
        if cancel.is_cancelled() { row.status = "cancelled"; return; }
        if Instant::now() >= deadline { row.status = "batch_timeout"; return; }
        let target = match self.target(value, options) {
            Ok(target) => target,
            Err(reason) => { row.status = reason; return; }
        };
        row.doi = Some(target.doi.clone());
        let record = match http::fetch(self.http.as_ref(), &self.key, &target.doi, cancel, deadline) {
            Ok(record) => record,
            Err(status) => { row.status = status; return; }
        };
        row.status = if record.abstract_text.is_empty() { "no_abstract" } else { "found" };
        if options.update && !record.abstract_text.is_empty() {
            self.save(&target, &record.abstract_text, options.overwrite, row, cancel);
        }
        row.record = Some(record);
    }

    /// 解析摘要目标并校验 DOI 安全性。
    fn target(&self, input: &str, options: &Options<'_>) -> Result<AbstractTarget, &'static str> {
        let target = self.db.with_db(|db| db.abstract_target(input, options.by_id, options.update))
            .map_err(|_| "library_read_failed")?
            .ok_or(if options.by_id { "work_not_found" } else { "invalid_doi" })?;
        if target.doi.is_empty() { return Err("missing_doi"); }
        if target.doi.len() > 512 || target.doi.chars().any(char::is_control) || target.doi.contains(&self.key) {
            return Err("invalid_doi");
        }
        Ok(target)
    }

    /// 写入摘要并记录更新、保留或冲突结果。
    fn save(&self, target: &AbstractTarget, text: &str, overwrite: bool, row: &mut receipt::Row, cancel: &CancelToken) {
        let result = self.db.with_db_mut(|db| db.store_elsevier_abstract(target, text, overwrite, cancel));
        match result {
            Ok(saved) => {
                row.library = if saved.updated > 0 { "updated" } else if saved.conflicts > 0 { "conflict" }
                    else if saved.preserved > 0 { "preserved" } else { "no_matching_row" };
                row.saved = Some(saved);
            }
            Err(_) => row.library = if cancel.is_cancelled() { "cancelled" } else { "write_failed" },
        }
    }
}

/// 解析并校验摘要批次、标识类型和写入选项。
fn parse_options(args: &Value) -> Result<Options<'_>, AgentError> {
    let object = args.as_object().ok_or_else(|| invalid("参数必须为对象"))?;
    if object.keys().any(|key| !["query","input_type","update_library","overwrite"].contains(&key.as_str())) {
        return Err(invalid("存在不支持的参数"));
    }
    let query = args.get("query").and_then(Value::as_str).ok_or_else(|| invalid("缺少逗号分隔的 query"))?;
    if query.len() > 2000 { return Err(invalid("query 超过 2000 字节")); }
    let values: Vec<_> = query.split(',').map(str::trim).filter(|value| !value.is_empty()).collect();
    if values.is_empty() || values.len() > 25 { return Err(invalid("每次提供 1 至 25 项 DOI 或 work ID")); }
    let mode = match args.get("input_type") {
        None => "doi", Some(value) => value.as_str().ok_or_else(|| invalid("input_type 必须为字符串"))?,
    };
    let by_id = match mode.trim().to_ascii_lowercase().as_str() {
        "" | "doi" | "dois" => false, "work_id" | "work_ids" | "id" | "ids" => true,
        _ => return Err(invalid("input_type 必须为 doi 或 work_id")),
    };
    Ok(Options { values, by_id, update: bool_arg(args, "update_library", true)?, overwrite: bool_arg(args, "overwrite", false)? })
}

/// 读取布尔选项，缺省时采用默认值。
fn bool_arg(args: &Value, name: &str, default: bool) -> Result<bool, AgentError> {
    match args.get(name) {
        None => Ok(default),
        Some(value) => value.as_bool().ok_or_else(|| invalid(format!("{name} 必须为布尔值"))),
    }
}

/// 构造摘要工具参数无效错误。
fn invalid(message: impl Into<String>) -> AgentError { AgentError::InvalidInput(message.into()) }
