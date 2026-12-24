//! 会话消息下标与真实用户轮次定位。

use crate::convert::ChatMessage;

/// 遍历真实用户轮次，略过同轮补充消息。
pub fn user_turn_indices(messages: &[ChatMessage]) -> impl Iterator<Item = usize> + '_ {
    let mut previous = None;
    messages.iter().enumerate().filter_map(move |(index, message)| {
        if message.role != "user" { return None; }
        let id = message.turn_id.as_deref().filter(|id| !id.is_empty());
        if id.is_some() && previous == id { return None; }
        if id.is_none() && message.content.starts_with("[上下文摘要｜") { return None; }
        previous = id;
        Some(index)
    })
}

/// 优先用轮次标识，兼容没有标识的旧记录。
pub fn user_turn_for_message(messages: &[ChatMessage], index: usize) -> Option<usize> {
    let message = messages.get(index)?;
    let id = message.turn_id.as_deref().filter(|id| !id.is_empty());
    let mut starts = user_turn_indices(&messages[..=index]);
    if let Some(id) = id {
        let found = starts.find(|&i| messages[i].turn_id.as_deref() == Some(id));
        if found.is_some() { return found; }
    }
    user_turn_indices(&messages[..=index]).last()
}
