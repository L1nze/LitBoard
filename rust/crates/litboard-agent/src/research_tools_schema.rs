//! 调研库、多源联网发现、语义搜索、引文图、计划与下载工具的 JSON Schema 声明。

use crate::convert::ToolDefinition;
use serde_json::{Value, json};

/// 构造单条工具定义。
fn def(name: &str, description: &str, parameters: Value) -> ToolDefinition {
    ToolDefinition { name: name.into(), description: description.into(), parameters }
}

/// 返回本地调研与正文查询工具定义。
fn research_read_schemas() -> Vec<ToolDefinition> {
    vec![
        def("fulltext_search", "跨主库全文检索，返回附件 ID、1 基物理页或 EPUB 章节及片段；可用 nextOffset 续取命中。", json!({
            "type": "object", "required": ["query"],
            "properties": { "query": { "type": "string" }, "attachmentId": { "type": "string" }, "offset": { "type": "integer", "minimum": 0 }, "limit": { "type": "integer" }, "pageOffset": { "type": "integer", "minimum": 0, "description": "命中页过多时，以 hitOffset 作为 offset、limit=1、nextPageOffset 作为 pageOffset 续取" } }
        })),
        def("list_pdf_annotations", "列出 PDF/EPUB 批注，含批注 ID、附件 ID 和 1 基页码或章节；按 nextOffset 续取。", json!({
            "type": "object",
            "properties": { "paperId": { "type": "string" }, "attachmentId": { "type": "string" }, "query": { "type": "string" }, "offset": { "type": "integer", "minimum": 0 }, "limit": { "type": "integer", "maximum": 50 } }
        })),
        def("search_research", "在本地调研库 research.db 中按关键词/年份检索已发现文献。", json!({
            "type": "object",
            "properties": { "query": { "type": "string" }, "yearFrom": { "type": "integer" }, "yearTo": { "type": "integer" }, "limit": { "type": "integer" } }
        })),
        def("get_research_work", "按调研 ID（含 W 或 local:）或 DOI 读取详情。abstract 最多 2000 字符，abstractProvider 和 snippet.provider 标示来源，同时返回原生编号和链接。", json!({
            "type": "object",
            "properties": { "workId": { "type": "string" }, "doi": { "type": "string" } },
            "anyOf": [{ "required": ["workId"] }, { "required": ["doi"] }]
        })),
        def("read_work_fulltext", "按字符窗口分页读取调研库文献已抓取全文。", json!({
            "type": "object", "required": ["workId"],
            "properties": { "workId": { "type": "string" }, "fromChar": { "type": "integer" }, "length": { "type": "integer" } }
        })),
    ]
}

/// 引文图工具。
fn graph_schemas() -> Vec<ToolDefinition> {
    crate::research_tools::graph_tools::definitions()
}

/// 声明联网检索及摘要回填参数。
fn network_discovery_schemas() -> Vec<ToolDefinition> {
    vec![
        paper_search_schema(),
        def("get_work", "用 DOI、OpenAlex ID 或精确标题解析文献。本地已有时直接读取，缺失时联网补查。", json!({
            "type":"object","required":["query"],"properties":{"query":{"type":"string"}}
        })),
        claim_search_schema(),
        def("search_semanticscholar", "定向检索 Semantic Scholar 学术数据库并落入调研库。", json!({
            "type": "object", "required": ["query"],
            "properties": { "query": { "type": "string" }, "limit": { "type": "integer" }, "yearFrom": { "type": "integer" }, "yearTo": { "type": "integer" }, "openAccessOnly": { "type": "boolean", "description": "仅返回有开放获取 PDF 的条目，默认 false" } }
        })),
        def("search_crossref", "定向检索 CrossRef DOI 元数据库并落入调研库。", json!({
            "type": "object", "required": ["query"],
            "properties": { "query": { "type": "string" }, "limit": { "type": "integer" }, "yearFrom": { "type": "integer" }, "yearTo": { "type": "integer" } }
        })),
        def("backfill_abstracts", "按 DOI 补存真正缺失的摘要。省略 workIds 时轮转扫描，最多 300 篇。指定 workIds 时保持逐项回执，每批最多尝试 10 项。", json!({
            "type": "object",
            "properties": { "workIds": { "type": "array", "minItems": 1, "maxItems": 100, "items": { "type": "string" } },
                "limit": { "type": "integer", "minimum": 1, "maximum": 300, "default": 100 } }
        })),
        def("fetch_page", "读取公开学术网页，按 nextOffset 续读。仅在用户要求保存时，首块用 paperId 登记文献快照并建立全文索引，或用 saveToSession 保存当前会话正文。写入需授权。", json!({
            "type": "object", "required": ["url"],
            "properties": { "url": { "type": "string" }, "offset": { "type":"integer", "minimum":0 },
                "paperId": { "type":"string" }, "saveToSession": { "type":"boolean" },
                "sessionId": { "type":"string", "description":"旧参数，仅接受当前会话 ID" } }
        })),
    ]
}

/// 学术精读与外部学术服务工具。
fn research_extra_schemas() -> Vec<ToolDefinition> {
    vec![
        summary_schema(),
        def("autocomplete_entity", "调用 OpenAlex 自动补全作者 / 机构 / 期刊 / 概念实体的规范 ID 与名称。", json!({
            "type": "object", "required": ["query"],
            "properties": { "entityType": { "type": "string", "enum": ["authors", "institutions", "sources", "concepts", "publishers", "funders"] },
                "entity": { "type": "string", "enum": ["authors", "institutions", "sources", "concepts", "publishers", "funders"], "description": "entityType 的旧别名" },
                "query": { "type": "string" }, "limit": { "type": "integer" } }
        })),
        def("search_scopus", "配置 Elsevier API Key 时检索 Scopus 学术库并落入调研库；未配 Key 返回配置指引。", json!({
            "type": "object", "required": ["query"],
            "properties": { "query": { "type": "string" }, "limit": { "type": "integer" }, "yearFrom": { "type": "integer" }, "yearTo": { "type": "integer" } }
        })),
        def("web_search", "经显式开关与学术域白名单守卫的 TinyFish 科研网页检索（未启用/未配 Key 返回清晰提示）。", json!({
            "type": "object", "required": ["query"],
            "properties": { "query": { "type": "string" }, "limit": { "type": "integer" } }
        })),
        def("render_pdf_pages", "经授权查看正式库 PDF 的 1 基物理页。先读正文；需要核对图表、公式或扫描页时再调用。", json!({
            "type":"object","required":["paperId","pages"],
            "properties":{"paperId":{"type":"string"},"attachmentId":{"type":"string","description":"省略时用主 PDF"},
                "pages":vision_pages(),"scale":{"type":"number"}}
        })),
    ]
}

/// 返回独立于研究库的计划工具定义。
pub(crate) fn plan_session_write_schemas() -> Vec<ToolDefinition> {
    vec![
        def("read_research_plan", "读取当前会话的调研任务计划与进度。", json!({ "type": "object", "properties": {} })),
        def("update_research_plan", "更新计划。进行中或完成的步骤必须满足依赖，完成需成功工具证据或已登记的会话附件。", json!({
            "type": "object", "required": ["goal", "steps"],
            "properties": {
                "goal": { "type": "string" },
                "steps": { "type": "array", "items": { "type": "object", "required": ["content", "status"],
                    "properties": { "id": { "type": "string" }, "content": { "type": "string" },
                        "status": { "type": "string", "enum": ["pending", "in_progress", "completed", "blocked"] },
                        "dependsOn": { "type": "array", "items": { "type": "string" } },
                        "artifacts": { "type": "array", "items": { "type": "string" }, "description": "已登记会话附件的 ID 或相对路径" },
                        "evidenceCallIds": { "type": "array", "items": { "type": "string" }, "description": "本次请求中的 [cN] 或真实工具调用 ID" },
                        "evidenceIds": { "type": "array", "items": { "type": "string" } },
                        "note": { "type": "string" } } } }
            }
        })),
    ]
}

/// 声明工具支持的物理页范围。
fn vision_pages() -> Value {
    json!({"type":"array","minItems":1,"maxItems":4,"items":{"type":"integer","minimum":1}})
}

/// 发布独立于调研库的当前会话附件工具。
pub fn session_tool_definitions() -> Vec<ToolDefinition> {
    let selector = json!([{"required":["file"]},{"required":["attachmentId"]}]);
    vec![
        def("list_session_files", "列出当前会话附件及已获取的字符和视觉页范围。用 nextFromIndex 续取。", json!({
            "type":"object","properties":{"fromIndex":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":20}}
        })),
        def("search_session_file", "定位当前会话附件中的关键词，用 nextOffset 续查或按 matchOffset 开始精读。", json!({
            "type":"object","required":["query"],"anyOf":selector,
            "properties":{"file":{"type":"string"},"attachmentId":{"type":"string"},"query":{"type":"string","maxLength":256},
                "fromChar":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":10}}
        })),
        def("read_session_file", "按 nextFromChar 分页读取登记的文本、PDF、EPUB 或 Office；图片需视觉模型和授权。", json!({
            "type":"object","anyOf":selector,
            "properties":{"file":{"type":"string"},"attachmentId":{"type":"string"},
                "fromChar":{"type":"integer","minimum":0},"capChars":{"type":"integer","minimum":1,"maximum":12000}}
        })),
        def("render_session_pdf_pages", "经授权查看当前会话 PDF 的指定 1 基物理页。", json!({
            "type":"object","required":["pages"],"anyOf":selector,
            "properties":{"file":{"type":"string"},"attachmentId":{"type":"string"},"pages":vision_pages(),"scale":{"type":"number"}}
        })),
    ]
}

/// 调研入库与下载写入工具。
fn research_write_schemas() -> Vec<ToolDefinition> {
    vec![
        def("collect_papers", "将调研文献收入正式主库，默认当前文件夹；按可靠身份合并并返回 workId/paperId（需权限审批）。", json!({
            "type": "object", "required": ["workIds"],
            "properties": { "workIds": { "type": "array", "maxItems": 50, "items": { "type": "string" } }, "folderId": { "type": "string" } }
        })),
        def("download_pdfs", "按 workIds 下载 OA PDF 到当前会话附件，返回 file/workId；仅 items 明确指定 paperId 时直接挂接主库。下载需权限审批，收入会话文件另行调用 add_pdfs_to_folder。", json!({
            "type": "object", "oneOf": [{"required":["workIds"]},{"required":["items"]}],
            "properties": {
                "workIds": { "type": "array", "maxItems": 20, "items": { "type": "string" } },
                "items": { "type": "array", "maxItems": 5, "items": { "type": "object", "required": ["url", "title"],
                    "properties": { "paperId": { "type": "string" }, "workId": { "type": "string" }, "url": { "type": "string" }, "title": { "type": "string" } } } }
            }
        })),
        def("download_pdf", "兼容 LitMCP：按逗号分隔 work_ids 下载到当前会话附件（需权限审批）。save_to_project 默认 false；桌面端不自动写项目目录，请先下载再另行导出。", json!({
            "type": "object", "required": ["work_ids"],
            "properties": { "work_ids": { "type": "string" }, "save_to_project": { "type": "boolean", "default": false } }
        })),
        def("add_pdfs_to_folder", "单独审批后将已登记会话 PDF 按 workId 受管收入主库，或用 paperIds 为既有文献新增文件夹归属。files 默认当前文件夹。", json!({
            "type": "object", "oneOf": [{"required":["files"]},{"required":["paperIds","folderId"]}],
            "properties": {
                "files": { "type": "array", "maxItems": 20, "items": { "type": "object", "required": ["file","workId"], "properties": { "file": { "type": "string" }, "workId": { "type": "string" } } } },
                "paperIds": { "type": "array", "items": { "type": "string" } }, "folderId": { "type": "string" }
            }
        })),
    ]
}

/// 汇总调研、计划、会话和下载工具。
pub fn research_tool_definitions() -> Vec<ToolDefinition> {
    let mut all = research_read_schemas();
    all.extend(crate::catalog_tools::definitions());
    all.extend(crate::research_tools_ops::litmcp_search::definitions());
    all.push(crate::elsevier_tool::definition());
    all.extend(graph_schemas());
    all.extend(network_discovery_schemas());
    all.extend(research_extra_schemas());
    all.extend(plan_session_write_schemas());
    all.extend(session_tool_definitions());
    all.extend(research_write_schemas());
    for def in &mut all { crate::research_tools_ops::litmcp_search::add_rank(def); }
    all
}

/// 按主题发现题录。
fn paper_search_schema()->ToolDefinition {
    def("search_papers", "按主题检索文献。默认关键词，yearFrom 缺省为 2022，0 表示不限。semantic 仅在用户已选择时向 OpenAlex 发起一次服务端语义检索。检索 OpenAlex、Crossref、arXiv、PubMed、Europe PMC 预印本与中文学术源，合并并落盘调研库。", json!({
        "type": "object", "required": ["query"],
        "properties": {
            "query": { "type": "string" },
            "sources": { "type": "array", "items": { "type": "string", "enum": ["openalex", "crossref", "arxiv", "pubmed", "preprints", "semanticscholar", "scopus", "pubscholar", "cnki", "wanfang", "cqvip"] } },
            "documentType": { "type": "string", "enum": ["journal", "master", "doctoral"] },
            "limit": { "type": "integer", "minimum":1, "maximum":25 },
            "mode": { "type":"string", "enum":["keyword","semantic"] },
            "perSource": { "type": "integer" }, "yearFrom": { "type": "integer" }, "yearTo": { "type": "integer" }
        }
    }))
}

/// 按论点进行证据检索。
fn claim_search_schema()->ToolDefinition {
    def("find_literature", "为论点查找可核验的原文证据。主题检索请用 search_papers。", json!({
        "type":"object","properties":{
            "text":{"type":"string"}, "claims":{"type":"array","items":{"type":"string"},"maxItems":8},
            "claimsEn":{"type":"array","items":{"type":"string"}},
            "claims_en":{"type":"array","items":{"type":"string"}},
            "publication_year":{"type":"string","description":"YYYY、YYYY-YYYY 或 >2021"},
            "per_claim":{"type":"integer","minimum":1,"maximum":10},
            "remote_claim_budget":{"type":"integer","minimum":0,"maximum":4},
            "route_limit":{"type":"integer","minimum":1,"maximum":20},
            "timeout_seconds":{"type":"integer","minimum":1,"maximum":60},
            "perClaim":{"type":"integer","minimum":1,"maximum":10},
            "remoteClaimBudget":{"type":"integer","minimum":0,"maximum":4},
            "yearFrom":{"type":"integer"},"yearTo":{"type":"integer"},
            "sources":{"type":"array","items":{"type":"string"}},
            "query":{"type":"string","description":"兼容旧版按关键词发现"}
        }
    }))
}

/// 按页和字符精读。
fn summary_schema()->ToolDefinition {
    def("summarize_paper", "分批读取已登记 PDF/EPUB 或已存调研正文。fetch_fulltext=true 经宿主审批可获取缺失的调研正文；默认本地读取。按 nextCall 或 next_offset 续读；end_of_source=true 时停止。complete 仅表示当前正文源读完，缺页、abstract_only 或无正文不能作为全文证据。", json!({
        "type": "object", "anyOf": [{"required":["paperId"]},{"required":["workId"]},{"required":["work_id"]}],
        "properties": { "paperId": { "type": "string" }, "attachmentId": { "type": "string" }, "workId": { "type": "string" }, "work_id": { "type": "string" },
            "from": { "type": "integer" }, "fromChar": { "type": "integer" }, "offset": { "type": "integer" }, "length": { "type": "integer" }, "maxChars": { "type": "integer" },
            "fetch_fulltext": { "type": "boolean", "default": false, "description": "仅首次从起点读取缺正文的现存调研文献时显式申请 PDF 正文获取和本地文字缓存" },
            "use_openalex_content_api": { "type": "boolean", "const": false, "default": false, "description": "付费 OpenAlex Content 接口未启用" },
            "source": { "type": "string", "enum": ["fulltext", "abstract"], "description": "续读时保持 nextCall 的证据源" } }
    }))
}
