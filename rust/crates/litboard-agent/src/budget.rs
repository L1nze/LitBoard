//! 请求预算护栏、重试策略、轮次端点固定（TurnPin）与卡死检测。

use crate::error::AgentError;
use crate::protocol::ApiDialect;
use std::collections::{HashMap, VecDeque};

/// 默认单轮最大步数上限。
pub const DEFAULT_MAX_STEPS: usize = 40;
/// 默认单工具结果字符上限。
pub const DEFAULT_TOOL_OUTPUT_CAP: usize = 12_000;
/// 默认上下文 token 预算。
pub const DEFAULT_CONTEXT_TOKENS: u64 = 256_000;
/// 默认单次回复输出上限。
pub const DEFAULT_MAX_OUTPUT_TOKENS: u32 = 12_800;
/// `Retry-After` 超过 10 秒不再自动退避，交由用户稍后续接。
pub const MAX_AUTO_RETRY_AFTER_SECS: u64 = 10;

/// 单轮助手执行的预算与防卡死护栏。
#[derive(Debug, Clone)]
pub struct RequestBudget {
    /// 单轮允许的最大模型-工具步数。
    pub max_steps: usize,
    /// 单个工具结果进入上下文的字符上限。
    pub tool_output_cap: usize,
    /// 上下文窗口 token 预算。
    pub context_tokens: u64,
    /// 单次回复输出 token 上限。
    pub max_output_tokens: u32,
    steps: usize,
    recent_signatures: VecDeque<String>,
}

impl Default for RequestBudget {
    fn default() -> Self {
        Self {
            max_steps: DEFAULT_MAX_STEPS,
            tool_output_cap: DEFAULT_TOOL_OUTPUT_CAP,
            context_tokens: DEFAULT_CONTEXT_TOKENS,
            max_output_tokens: DEFAULT_MAX_OUTPUT_TOKENS,
            steps: 0,
            recent_signatures: VecDeque::new(),
        }
    }
}

impl RequestBudget {
    /// 从已保存的助手设置构造单轮预算。
    pub fn from_limits(context_tokens: u32, max_output_tokens: u32) -> Self {
        let mut budget = Self::default();
        if context_tokens > 0 { budget.context_tokens = u64::from(context_tokens); }
        if max_output_tokens > 0 { budget.max_output_tokens = max_output_tokens; }
        budget
    }

    /// 开启新一轮时清零单轮步数与重复签名窗口。
    pub fn reset_turn(&mut self) {
        self.steps = 0;
        self.recent_signatures.clear();
    }

    /// 登记一次工具步骤并校验是否超过步数上限。
    pub fn record_step(&mut self, tool_name: &str, args_json: &str) -> Result<(), AgentError> {
        self.count_step()?;
        let sig = format!("{tool_name}#{args_json}");
        self.recent_signatures.push_back(sig);
        while self.recent_signatures.len() > 8 {
            self.recent_signatures.pop_front();
        }
        Ok(())
    }

    /// 计入单轮预算，不登记未执行的工具签名。
    pub(crate) fn count_step(&mut self) -> Result<(), AgentError> {
        self.steps += 1;
        if self.steps > self.max_steps {
            return Err(AgentError::BudgetExceeded(format!("已达单轮最大步数上限（{}）", self.max_steps)));
        }
        Ok(())
    }

    /// 判断最近 4 次工具调用中是否出现同工具同参数重复 ≥ 2 次（卡死检测）。
    pub fn is_stuck(&self) -> bool {
        let recent: Vec<&String> = self.recent_signatures.iter().rev().take(4).collect();
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for sig in recent {
            let entry = counts.entry(sig.as_str()).or_default();
            *entry += 1;
            if *entry >= 2 {
                return true;
            }
        }
        false
    }

    /// 返回当前上下文预算对应的历史消息条数窗口（40..=400）。
    pub fn history_message_cap(&self) -> usize {
        ((self.context_tokens / 1000) as usize).clamp(40, 400)
    }

    /// 返回当前轮已消耗步数。
    pub fn steps(&self) -> usize {
        self.steps
    }
}

/// 流式模型请求重试策略（最多退避 2 次，遵守 Retry-After ≤ 10s）。
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    /// 允许的最大重试次数（默认 2，即最多尝试 3 次）。
    pub max_retries: usize,
    /// 基础退避毫秒数（默认 500ms，指数增长）。
    pub base_delay_ms: u64,
    /// 自动等待的最大 Retry-After 秒数（默认 10 秒）。
    pub max_retry_after_secs: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 2,
            base_delay_ms: 500,
            max_retry_after_secs: MAX_AUTO_RETRY_AFTER_SECS,
        }
    }
}

/// 轮次固定的端点凭据与协议快照，防止中途改配置污染同一轮后续工具调用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnPin {
    /// 固定的服务商 Base URL。
    pub base_url: String,
    /// 固定的 API Key（仅保留于主进程/核心侧）。
    pub api_key: String,
    /// 固定的接口协议形态。
    pub dialect: ApiDialect,
}

/// 按 `(session_id, turn_id)` 固定端点配置的容量有界存储（上限 50）。
#[derive(Debug, Default)]
pub struct TurnPinStore {
    entries: HashMap<String, TurnPin>,
    order: VecDeque<String>,
    cap: usize,
}

impl TurnPinStore {
    /// 创建指定容量的轮次固定表（默认 50）。
    pub fn new(cap: usize) -> Self {
        Self { entries: HashMap::new(), order: VecDeque::new(), cap: cap.max(1) }
    }

    /// 获取或固定本轮配置，已存在时严格沿用轮初快照。
    pub fn get_or_pin(&mut self, session_id: &str, turn_id: &str, pin: TurnPin) -> TurnPin {
        let key = format!("{session_id}|{turn_id}");
        if let Some(existing) = self.entries.get(&key) {
            return existing.clone();
        }
        if self.entries.len() >= self.cap
            && let Some(oldest) = self.order.pop_front()
        {
            self.entries.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, pin.clone());
        pin
    }
}

/// 粗估文本 token 数：CJK 约 1 token/字，其余字符约 1 token/4 字符。
pub fn estimate_tokens(text: &str) -> u64 {
    let mut cjk = 0u64;
    let mut other = 0u64;
    for ch in text.chars() {
        if ('\u{3400}'..='\u{9fff}').contains(&ch) || ('\u{3040}'..='\u{30ff}').contains(&ch) {
            cjk += 1;
        } else {
            other += 1;
        }
    }
    cjk + other.div_ceil(4)
}
