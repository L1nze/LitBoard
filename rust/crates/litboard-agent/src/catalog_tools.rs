//! 模型可执行的独立调研目录查询、统计、BibTeX 导出与综述流程提示。

#[path = "catalog_export.rs"]
mod export;

use crate::{AgentError, ResearchToolDeps, SessionStore, ToolDefinition, ToolExecutionContext, ToolRegistry};
use crate::permissions::ToolSecurityPolicy;
use litboard_net::CancelToken;
use litboard_research::{ResearchError, SharedResearchDb, catalog_query::{CatalogReader, CATALOG_OUTPUT_BYTES}};
use serde_json::{Value, json};

const QUERY_HELP: &str = "仅查询当前调研 research.db。只允许单条只读 SELECT、非递归 WITH、只读 EXPLAIN、PRAGMA table_info(允许的表)。\
实际表 works(id,doi,title,year,pubdate,type,source_id,source_name,abstract,snippet,page_url,lang,cited_by,is_oa,oa_url,authors_json,refs_json,concepts_json,keywords_json,created_at,updated_at)，\
works_fulltext(work_id,content,chars,fetched_at)、works_fts(work_id,title,abstract,snippet,fulltext)、ext_ids、field_provenance、work_journals、merge_log、searches。\
支持 JOIN/聚合/窗口与 JSON 字段筛选；先 SELECT name FROM sqlite_master WHERE type='table' 或 PRAGMA table_info(works) 探索表结构。\
FTS5 trigram 示例：SELECT w.id,w.title,bm25(works_fts) AS rank FROM works_fts JOIN works w ON w.id=works_fts.work_id WHERE works_fts MATCH cjk_fts('锂电池') ORDER BY rank,w.id。\
短中文词（一至两个字）请使用 cjk_contains(w.title || ' ' || w.abstract,'极耳') 或 LIKE，可与三字以上 FTS 候选结合。禁止递归、写入、ATTACH、外部文件、任意扩展。\
返回有界 JSON；使用 limit 和 offset（nextOffset）分页，保持 SQL 和稳定排序不变。完整长文本请用 substr 分段读取。";
const REVIEW_PROMPT: &str = "根据用户提供的或本轮导出的真实 BibTeX 撰写文献综述。先读取已登记的 .bib 附件（read_session_file 按 nextFromChar 续读至完整，或使用用户提供的 BibTeX），\
核对每篇文献的引用键、作者、年份、题名及实际取得的摘要/正文证据。围绕共同研究问题组织文献，按该主题实际存在的方法或理论递进关系分组（可用基础、扩展、系统优化三层；以材料为准）。\
开头归纳核心科学或工程问题，主体自然衔接各方法的假设、证据、局限及相互关系，结尾总结待研究的问题。\
具体研究用作者姓名和标准 LaTeX \\cite{key} 引用，key 必须来自已读取的 BibTeX。不得编造引用、方法或结论；只有摘要/题名时如实限定证据范围，缺少支持时保留待核验标记。\
学术、清晰、连贯地撰写，依据实际材料选择结构。该提示仅提供工作流程，不发起网络、调用其他模型或自动生成综述。";

/// 四项独立调研目录工具的模型定义，由宿主统一注册。
pub fn definitions() -> Vec<ToolDefinition> {
    vec![
        definition("library_query", QUERY_HELP, json!({"sql":{"type":"string"}, "limit":{"type":"integer","minimum":1,"maximum":200,"default":50}, "offset":{"type":"integer","minimum":0,"maximum":20000,"default":0}}), &["sql"]),
        definition("library_stats", "统计当前调研库总数、年份、摘要/全文覆盖率、OA 比例、热门来源和主题；只读无网络。", json!({}), &[]),
        definition("library_export", "将明确选中的当前调研文献 ID 导出为会话附件 BibTeX，保持原权限审批。只接受选中 ID，禁止 * 或任意路径；宿主生成唯一 .bib 文件名，可用 read_session_file 读取。sort 用单个字段[:asc|desc]：id/title/publication_year/publication_date/cited_by_count/source_name/is_oa，默认年份降序；cite_key_style 可为 author_year 或 openalex_id。", json!({"work_ids":{"oneOf":[{"type":"array","items":{"type":"string"},"minItems":1,"maxItems":100},{"type":"string","description":"逗号分隔的实际 work ID"}]},"sort":{"type":"string"},"cite_key_style":{"type":"string","enum":["author_year","openalex_id"],"default":"author_year"}}), &["work_ids"]),
        definition("literature_review_prompt", "返回以用户提供或会话内真实 BibTeX 为依据的综述撰写流程、证据边界和引用规则；无网络或隐式模型调用。", json!({}), &[]),
    ]
}

/// 构造含参数约束的调研目录工具定义。
fn definition(name: &str, description: &str, properties: Value, required: &[&str]) -> ToolDefinition {
    ToolDefinition { name: name.into(), description: description.into(), parameters: json!({"type":"object","properties":properties,"required":required,"additionalProperties":false}) }
}

/// 注册实际执行函数，调研数据仅来自 ResearchToolDeps.research_db。
pub fn register(reg: &mut ToolRegistry, deps: &ResearchToolDeps) {
    let read = ToolSecurityPolicy { is_write: false, is_network: false, is_sensitive: false };
    let query_db = deps.research_db.clone();
    reg.register_approved_context_tool("library_query", "只读 SQL 筛选调研文献", read, move |args, ctx| {
        check_args(args, &["sql", "limit", "offset"])?;
        let sql = string_arg(args,"sql")?.ok_or_else(|| invalid("缺少 sql"))?;
        let limit = number_arg(args,"limit",50)?;
        let offset = number_arg(args,"offset",0)?;
        let mut reader = reader(&query_db, ctx.cancel)?;
        reader.query(sql,limit,offset).map_err(|e| research_error(e,ctx.cancel))
    });
    let stats_db = deps.research_db.clone();
    reg.register_approved_context_tool("library_stats", "调研库统计", read, move |args, ctx| {
        check_args(args,&[])?;
        let value = reader(&stats_db,ctx.cancel)?.stats().map_err(|e| research_error(e, ctx.cancel))?;
        if value.to_string().len() > CATALOG_OUTPUT_BYTES { return Err(invalid("统计结果超过输出预算")); }
        Ok(value)
    });
    let export_db = deps.research_db.clone();
    let store = deps.session_store.clone();
    let write = ToolSecurityPolicy { is_write: true, is_network: false, is_sensitive: true };
    reg.register_approved_context_tool("library_export", "经审批保存调研文献 BibTeX", write, move |args, ctx| export::export(&export_db,store.as_ref(),args,ctx));
    reg.register_read_tool("literature_review_prompt", "基于 BibTeX 的综述工作流程", false, false, |args,_| {
        check_args(args,&[])?;
        Ok(json!({"ok":true,"prompt":REVIEW_PROMPT}))
    });
}

/// 检查取消状态后打开调研目录只读查询器。
fn reader(db: &SharedResearchDb, cancel: &CancelToken) -> Result<CatalogReader, AgentError> {
    cancel.check()?;
    db.with_db(|db| db.catalog_reader(cancel)).map_err(|e| research_error(e,cancel))
}

/// 转换调研库错误，优先报告取消并限制消息长度。
fn research_error(error: ResearchError, cancel: &CancelToken) -> AgentError {
    if cancel.is_cancelled() { return AgentError::Cancelled; }
    let msg: String = error.to_string().chars().take(400).collect();
    invalid(format!("调研目录操作失败：{msg}"))
}

/// 构造工具参数无效错误。
fn invalid(reason: impl Into<String>) -> AgentError { AgentError::InvalidInput(reason.into()) }

/// 检查工具参数对象并拒绝未声明字段。
fn check_args(args: &Value, allowed: &[&str]) -> Result<(), AgentError> {
    let object = args.as_object().ok_or_else(|| invalid("工具参数必须是对象"))?;
    if object.keys().any(|key| !allowed.contains(&key.as_str())) { return Err(invalid("不支持的工具参数")); }
    Ok(())
}

/// 读取可选字符串参数并校验类型。
fn string_arg<'a>(args: &'a Value, name: &str) -> Result<Option<&'a str>, AgentError> {
    match args.get(name) { None | Some(Value::Null) => Ok(None), Some(value) => value.as_str().map(Some).ok_or_else(|| invalid(format!("{name} 必须是字符串"))) }
}

/// 读取非负整数参数，缺省时采用默认值。
fn number_arg(args: &Value, name: &str, default: usize) -> Result<usize, AgentError> {
    match args.get(name) {
        None => Ok(default), Some(value) => value.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| invalid(format!("{name} 必须是非负整数"))),
    }
}
