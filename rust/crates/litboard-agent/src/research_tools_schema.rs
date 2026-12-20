//! 调研库、多源联网发现、语义搜索、引文图、计划与下载工具的 JSON Schema 声明。

use crate::convert::ToolDefinition;
use serde_json::{Value, json};

/// 构造单条工具定义。
fn def(name: &str, description: &str, parameters: Value) -> ToolDefinition {
    ToolDefinition { name: name.into(), description: description.into(), parameters }
}

/// 返回本地全文、批注与调研库检索/图谱工具 Schema（8 个）。
fn research_read_schemas() -> Vec<ToolDefinition> {
    vec![
        def("fulltext_search", "跨主库执行 FTS5/CJK 全文检索，返回命中文献与页码片段。", json!({
            "type": "object", "required": ["query"],
            "properties": { "query": { "type": "string" }, "limit": { "type": "integer" } }
        })),
        def("list_pdf_annotations", "列出指定文献或全库的 PDF/EPUB 高亮与批注。", json!({
            "type": "object",
            "properties": { "paperId": { "type": "string" }, "query": { "type": "string" } }
        })),
        def("search_research", "在本地调研库 research.db 中按关键词/年份检索已发现文献。", json!({
            "type": "object",
            "properties": { "query": { "type": "string" }, "yearFrom": { "type": "integer" }, "yearTo": { "type": "integer" }, "limit": { "type": "integer" } }
        })),
        def("get_research_work", "读取调研库单篇文献完整详情（含摘要、作者、DOI、OA 链接与引用列表）。", json!({
            "type": "object", "required": ["workId"],
            "properties": { "workId": { "type": "string" } }
        })),
        def("read_work_fulltext", "按字符窗口分页读取调研库文献已抓取全文。", json!({
            "type": "object", "required": ["workId"],
            "properties": { "workId": { "type": "string" }, "fromChar": { "type": "integer" }, "length": { "type": "integer" } }
        })),
        def("build_graph", "基于调研库文献引用边构建引文网络（计算社区、PageRank 与关键桥节点并同步到纯 Rust 引文图视图）。", json!({
            "type": "object",
            "properties": { "seedIds": { "type": "array", "items": { "type": "string" } }, "depth": { "type": "integer" }, "maxNodes": { "type": "integer" } }
        })),
        def("graph_neighbors", "查询当前引文图中指定文献节点的直接施引与被引邻居。", json!({
            "type": "object", "required": ["workId"],
            "properties": { "workId": { "type": "string" } }
        })),
    ]
}

/// 返回联网文献发现、回填与学术网页抓取工具 Schema（5 个）。
fn network_discovery_schemas() -> Vec<ToolDefinition> {
    vec![
        def("find_literature", "并发检索 OpenAlex / CrossRef / Semantic Scholar / 中文源（PubScholar / CNKI / 万方），含汉字自动路由中文源并去重写入调研库。", json!({
            "type": "object", "required": ["query"],
            "properties": {
                "query": { "type": "string" },
                "sources": { "type": "array", "items": { "type": "string", "enum": ["openalex", "crossref", "semanticscholar", "pubscholar", "cnki", "wanfang"] } },
                "perSource": { "type": "integer" }, "yearFrom": { "type": "integer" }, "yearTo": { "type": "integer" }
            }
        })),
        def("search_semanticscholar", "定向检索 Semantic Scholar 学术数据库并落入调研库。", json!({
            "type": "object", "required": ["query"],
            "properties": { "query": { "type": "string" }, "limit": { "type": "integer" }, "yearFrom": { "type": "integer" }, "yearTo": { "type": "integer" } }
        })),
        def("search_crossref", "定向检索 CrossRef DOI 元数据库并落入调研库。", json!({
            "type": "object", "required": ["query"],
            "properties": { "query": { "type": "string" }, "limit": { "type": "integer" }, "yearFrom": { "type": "integer" }, "yearTo": { "type": "integer" } }
        })),
        def("backfill_abstracts", "按 DOI 联网回填调研库中缺失摘要的文献元数据。", json!({
            "type": "object", "required": ["workIds"],
            "properties": { "workIds": { "type": "array", "items": { "type": "string" } } }
        })),
        def("fetch_page", "经公开学术域白名单安全抓取学术网页正文（拦截私网与非学术越域）。", json!({
            "type": "object", "required": ["url"],
            "properties": { "url": { "type": "string" } }
        })),
        def("summarize_paper", "读取文献元数据、摘要、已索引全文（带字符上限）与 PDF 批注，返回结构化精读要点上下文。", json!({
            "type": "object",
            "properties": { "paperId": { "type": "string" }, "workId": { "type": "string" }, "maxChars": { "type": "integer" } }
        })),
        def("autocomplete_entity", "调用 OpenAlex 自动补全作者 / 机构 / 期刊 / 概念实体的规范 ID 与名称。", json!({
            "type": "object", "required": ["query"],
            "properties": { "entityType": { "type": "string", "enum": ["authors", "institutions", "sources", "concepts"] }, "query": { "type": "string" }, "limit": { "type": "integer" } }
        })),
        def("search_scopus", "配置 Elsevier API Key 时检索 Scopus 学术库并落入调研库；未配 Key 返回配置指引。", json!({
            "type": "object", "required": ["query"],
            "properties": { "query": { "type": "string" }, "limit": { "type": "integer" }, "yearFrom": { "type": "integer" }, "yearTo": { "type": "integer" } }
        })),
        def("web_search", "经显式开关与学术域白名单守卫的 TinyFish 科研网页检索（未启用/未配 Key 返回清晰提示）。", json!({
            "type": "object", "required": ["query"],
            "properties": { "query": { "type": "string" }, "limit": { "type": "integer" } }
        })),
        def("render_pdf_pages", "将主库文献关联的 PDF 指定 1 基页渲染为受像素限幅的 PNG base64 图像块供视觉理解。", json!({
            "type": "object", "required": ["paperId"],
            "properties": { "paperId": { "type": "string" }, "pages": { "type": "array", "items": { "type": "integer" } }, "scale": { "type": "number" } }
        })),
        def("render_session_pdf_pages", "将当前会话上传的 PDF 附件指定 1 基页渲染为 PNG base64 图像块（含目录穿越防护）。", json!({
            "type": "object", "required": ["file"],
            "properties": { "file": { "type": "string" }, "pages": { "type": "array", "items": { "type": "integer" } }, "scale": { "type": "number" } }
        })),
    ]
}

/// 返回调研计划、会话附件与写入/下载工具 Schema（8 个）。
fn plan_session_write_schemas() -> Vec<ToolDefinition> {
    vec![
        def("read_research_plan", "读取当前会话的调研任务计划与进度。", json!({ "type": "object", "properties": {} })),
        def("update_research_plan", "创建或更新调研任务计划（completed 步骤必须附带真实成功的工具 evidenceIds 如 [\"c1\"]）。", json!({
            "type": "object", "required": ["goal", "steps"],
            "properties": {
                "goal": { "type": "string" },
                "steps": { "type": "array", "items": { "type": "object", "required": ["content", "status"],
                    "properties": { "id": { "type": "string" }, "content": { "type": "string" },
                        "status": { "type": "string", "enum": ["pending", "in_progress", "completed", "blocked"] },
                        "evidenceIds": { "type": "array", "items": { "type": "string" } }, "note": { "type": "string" } } } }
            }
        })),
        def("list_session_files", "列出当前会话已上传/保存的附件清单。", json!({ "type": "object", "properties": {} })),
        def("search_session_file", "按关键词在当前会话文本附件内检索匹配行。", json!({
            "type": "object", "required": ["file", "query"],
            "properties": { "file": { "type": "string" }, "query": { "type": "string" } }
        })),
        def("read_session_file", "按 fromChar 字符偏移分页续读会话文本附件。", json!({
            "type": "object", "required": ["file"],
            "properties": { "file": { "type": "string" }, "fromChar": { "type": "integer" }, "capChars": { "type": "integer" } }
        })),
        def("collect_papers", "将调研库中的指定文献收入正式主文献库（写入操作，需权限审批）。", json!({
            "type": "object", "required": ["workIds"],
            "properties": { "workIds": { "type": "array", "items": { "type": "string" } }, "folderId": { "type": "string" } }
        })),
        def("download_pdfs", "安全下载指定调研文献的 OA PDF 并关联至主库（写入操作，需权限审批）。", json!({
            "type": "object", "required": ["items"],
            "properties": { "items": { "type": "array", "items": { "type": "object", "required": ["url", "title"],
                "properties": { "paperId": { "type": "string" }, "workId": { "type": "string" }, "url": { "type": "string" }, "title": { "type": "string" } } } } }
        })),
        def("add_pdfs_to_folder", "将指定文献批量归入目标文件夹（写入操作，需权限审批）。", json!({
            "type": "object", "required": ["paperIds", "folderId"],
            "properties": { "paperIds": { "type": "array", "items": { "type": "string" } }, "folderId": { "type": "string" } }
        })),
    ]
}

/// 返回全部 21 个调研/计划/会话/下载扩展工具定义。
pub fn research_tool_definitions() -> Vec<ToolDefinition> {
    let mut all = research_read_schemas();
    all.extend(network_discovery_schemas());
    all.extend(plan_session_write_schemas());
    all
}
