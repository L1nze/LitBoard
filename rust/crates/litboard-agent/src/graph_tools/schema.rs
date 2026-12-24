//! 引文图工具模型 schema，兼容旧调用参数。

use crate::convert::ToolDefinition;
use serde_json::{Value, json};

/// 汇总本地和显式联网图工具。
pub(crate) fn definitions() -> Vec<ToolDefinition> {
    vec![
        build_definition(),
        def(
            "graph_analyze",
            "分析明确选中的论文诱导引文图（不会自动扩展）。work_ids 为单个或逗号分隔 ID，返回节点/边数、弱连通分量、孤立节点、PageRank、入度、出度、中介中心度和社区。",
            properties(),
            true,
        ),
        neighbors_definition(),
        def(
            "graph_expand_references",
            "单独审批后联网补查明确种子的真实参考文献（仅 DOI 或 OpenAlex ID，每次最多20次查询），缓存结果后重新调用 build_graph。",
            properties(),
            true,
        ),
        def(
            "graph_visualize",
            "经宿主审批将明确选中的引文图保存为当前会话内可交互、离线打开的单文件 HTML。超过120篇按重要性截取，返回已登记附件相对路径。禁止指定输出路径，无网络。",
            properties(),
            true,
        ),
    ]
}

/// 构建工具保留默认种子及旧深度和节点上限参数。
fn build_definition() -> ToolDefinition {
    let mut build = properties();
    build["depth"] = json!({"type":"integer","minimum":0,"maximum":3,"default":2});
    build["maxNodes"] = json!({"type":"integer","minimum":10,"maximum":300,"default":80});
    build["max_nodes"] = json!({"type":"integer","minimum":10,"maximum":300});
    def(
        "build_graph",
        "从本地调研库的明确种子沿引用扩展（不联网），计算引文网络并同步图谱面板。depth=0 仅用所选文献；seedIds/workIds 为旧参数，未指定则选本地被引前六篇。需要真实补库时单独调用 graph_expand_references；导出离线附件调用 graph_visualize。",
        build,
        false,
    )
}

/// 邻接工具明确方向及选区兼容语义。
fn neighbors_definition() -> ToolDefinition {
    let mut neighbors = properties();
    neighbors["direction"] = json!({"type":"string","enum":["in","out","both"],"default":"both"});
    def(
        "graph_neighbors",
        "直接查询调研库的引用邻接，不要求先建图。work_ids 只在所选集合内查询，旧 workId/workIds 查全本地库。direction=in 谁引用它，out 它引用谁，both 两者。",
        neighbors,
        true,
    )
}

/// 共享新旧种子 ID 模型字段。
fn properties() -> Value {
    let list = json!({"type":"array","items":{"type":"string"},"minItems":1,"maxItems":500});
    let flexible =
        json!({"oneOf":[{"type":"string","description":"单个或逗号分隔调研文献 ID"},list.clone()]});
    json!({"work_ids":flexible,"work_id":{"type":"string"},"workId":{"type":"string"},"workIds":list,"seedIds":list,"seed_ids":list})
}

/// 组装限定参数对象和明确 ID 的必填规则。
fn def(name: &str, description: &str, properties: Value, required_ids: bool) -> ToolDefinition {
    let mut parameters =
        json!({"type":"object","properties":properties,"additionalProperties":false});
    if required_ids {
        parameters["anyOf"] = json!(
            super::args::ID_FIELDS
                .iter()
                .map(|key| json!({"required":[key]}))
                .collect::<Vec<_>>()
        );
    }
    ToolDefinition {
        name: name.into(),
        description: description.into(),
        parameters,
    }
}
