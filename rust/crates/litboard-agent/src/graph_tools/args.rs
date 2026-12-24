//! 显式选择、旧参数别名和可视化输出位置校验。

use crate::AgentError;
use litboard_research::{GraphBuildOptions, graph_query::MAX_GRAPH_IDS};
use serde_json::Value;
use std::collections::HashSet;

pub(super) const ID_FIELDS: [&str; 6] = [
    "work_ids", "work_id", "workIds", "workId", "seedIds", "seed_ids",
];

/// 校验工具对象中只含声明的参数。
pub(super) fn check_args(raw: &Value, allowed: &[&str]) -> Result<(), AgentError> {
    let args = raw
        .as_object()
        .ok_or_else(|| invalid("图谱参数必须是对象"))?;
    if args.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(invalid("不支持的图谱参数"));
    }
    Ok(())
}

/// LitMCP 逗号字符串及 Rust/Electron ID 数组统一解析；不猜测空选择。
pub(super) fn ids(raw: &Value, required: bool) -> Result<Option<Vec<String>>, AgentError> {
    let mut found = ID_FIELDS
        .iter()
        .filter_map(|key| raw.get(key).map(|v| (*key, v)));
    let Some((_, value)) = found.next() else {
        return if required {
            Err(invalid("缺少 work_ids，请先选中明确的调研文献 ID"))
        } else {
            Ok(None)
        };
    };
    if found.next().is_some() {
        return Err(invalid("仅提供一种文献 ID 参数"));
    }
    let list = id_list(value)?;
    validate_ids(&list)?;
    let mut seen = HashSet::new();
    Ok(Some(
        list.into_iter()
            .filter(|id| seen.insert(id.clone()))
            .collect(),
    ))
}

/// 将两类 ID 参数转换为去除首尾空格的列表。
fn id_list(value: &Value) -> Result<Vec<String>, AgentError> {
    let list = match value {
        Value::String(text) => text
            .split(',')
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .take(MAX_GRAPH_IDS + 1)
            .map(str::to_owned)
            .collect(),
        Value::Array(list) if list.len() <= MAX_GRAPH_IDS => list
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::trim)
                    .map(str::to_owned)
                    .ok_or_else(|| invalid("文献 ID 须为字符串"))
            })
            .collect::<Result<_, _>>()?,
        _ => return Err(invalid("work_ids 应为单个 ID、逗号分隔字符串或 ID 数组")),
    };
    Ok(list)
}

/// 校验 ID 数量、长度及非法字符。
fn validate_ids(list: &[String]) -> Result<(), AgentError> {
    if list.is_empty()
        || list.len() > MAX_GRAPH_IDS
        || list.iter().any(|id| {
            id.is_empty() || id == "*" || id.len() > 256 || id.chars().any(char::is_control)
        })
    {
        return Err(invalid("须明确选择 1–500 个有效文献 ID"));
    }
    Ok(())
}

/// 旧 build_graph API 和当前 Rust 参数别名保留相同的边界。
pub(super) fn build_options(raw: &Value) -> Result<GraphBuildOptions, AgentError> {
    let mut allowed = ID_FIELDS.to_vec();
    allowed.extend(["depth", "maxNodes", "max_nodes"]);
    check_args(raw, &allowed)?;
    let depth = number(raw.get("depth"), 2)?.min(3);
    if raw.get("maxNodes").is_some() && raw.get("max_nodes").is_some() {
        return Err(invalid("仅提供一种节点上限参数"));
    }
    let max_nodes =
        number(raw.get("maxNodes").or_else(|| raw.get("max_nodes")), 80)?.clamp(10, 300);
    Ok(GraphBuildOptions { depth, max_nodes })
}

/// 读取可选非负整数参数。
fn number(value: Option<&Value>, default: usize) -> Result<usize, AgentError> {
    match value {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| invalid("深度和节点上限须为非负整数")),
    }
}

/// LitMCP 的 work_ids 仅看所选诱导图；旧 workId/workIds 查全库。
pub(super) fn selected_scope(raw: &Value) -> bool {
    raw.get("work_ids").is_some() || raw.get("work_id").is_some()
}

/// 验证并归一化邻接方向。
pub(super) fn direction(raw: &Value) -> Result<String, AgentError> {
    let direction = match raw.get("direction") {
        None | Some(Value::Null) => "both".to_owned(),
        Some(v) => v
            .as_str()
            .ok_or_else(|| invalid("direction 须为 in/out/both"))?
            .trim()
            .to_ascii_lowercase(),
    };
    if !matches!(direction.as_str(), "in" | "out" | "both") {
        return Err(invalid("direction 须为 in/out/both"));
    }
    Ok(direction)
}

/// 导出必须明确种子且不得指定自定义目录。
pub(super) fn visualize_ids(raw: &Value) -> Result<Vec<String>, AgentError> {
    let mut allowed = ID_FIELDS.to_vec();
    allowed.push("output_dir");
    check_args(raw, &allowed)?;
    if let Some(dir) = raw.get("output_dir")
        && !dir.is_null()
        && !dir.as_str().is_some_and(|s| s.trim().is_empty())
    {
        return Err(invalid("图谱只可保存到当前会话附件，不接受自定义输出路径"));
    }
    ids(raw, true)?.ok_or_else(|| invalid("缺少 work_ids"))
}

/// 构造统一参数错误。
fn invalid(reason: &str) -> AgentError {
    AgentError::InvalidInput(reason.into())
}
