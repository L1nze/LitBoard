//! 兼容旧批注的归属标记，并以标准状态往返。

use serde::{Deserialize, Deserializer, Serializer, ser::SerializeMap};
use serde_json::Value;

/// 读取旧标记并转换为标准归属状态。
pub(super) fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<Option<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Source {
        source_status: Option<String>,
        #[serde(default)]
        pending_association: Value,
    }

    let source = Source::deserialize(input)?;
    if source.pending_association.as_bool() == Some(true) {
        return Ok(Some("unresolved".into()));
    }
    Ok(source.source_status)
}

/// 只写出标准的归属状态字段。
pub(super) fn serialize<S: Serializer>(status: &Option<String>, output: S) -> Result<S::Ok, S::Error> {
    let mut fields = output.serialize_map(None)?;
    if let Some(status) = status {
        fields.serialize_entry("sourceStatus", status)?;
    }
    fields.end()
}
