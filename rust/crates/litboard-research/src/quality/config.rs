//! 期刊评级渠道选择与凭据保护。

use crate::ResearchError;
use std::fmt;

/// 期刊等级渠道优先级与注入的两项凭据。空 provider 或 auto 使用默认顺序。
#[derive(Clone, Default)]
pub struct RankConfig {
    /// auto、单渠道或逗号分隔的优先级。
    pub provider: String,
    /// SciGreat OneAPI Bearer 密钥。
    pub scigreat_key: String,
    /// EasyScholar secretKey。
    pub easyscholar_key: String,
}

impl fmt::Debug for RankConfig {
    /// 调试输出仅展示各评级渠道的凭据配置状态。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RankConfig")
            .field("scigreat_configured", &usable_key(&self.scigreat_key))
            .field("easyscholar_configured", &usable_key(&self.easyscholar_key))
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Provider {
    SciGreat,
    EasyScholar,
}

impl Provider {
    /// 返回期刊评级渠道的标准名称。
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::SciGreat => "scigreat",
            Self::EasyScholar => "easyscholar",
        }
    }
    /// 从配置读取对应评级渠道的密钥。
    pub(super) fn key(self, config: &RankConfig) -> &str {
        match self {
            Self::SciGreat => config.scigreat_key.trim(),
            Self::EasyScholar => config.easyscholar_key.trim(),
        }
    }
    /// 返回对应评级渠道的固定请求端点。
    pub(super) fn endpoint(self) -> &'static str {
        match self {
            Self::SciGreat => "https://open.scigreat.com/api/v1/getrank",
            Self::EasyScholar => "https://www.easyscholar.cc/open/getPublicationRank",
        }
    }
    /// 返回对应评级渠道的限速主机名。
    pub(super) fn host(self) -> &'static str {
        match self {
            Self::SciGreat => "open.scigreat.com",
            Self::EasyScholar => "www.easyscholar.cc",
        }
    }
}

/// 旧 MCP 的 auto 优先 SciGreat，其余按配置去重且跳过无效凭据。
pub(super) fn active_providers(config: &RankConfig) -> Result<Vec<Provider>, ResearchError> {
    let mode = config.provider.trim().to_ascii_lowercase();
    let mut order = Vec::new();
    if mode.is_empty() || mode == "auto" {
        order.extend([Provider::SciGreat, Provider::EasyScholar]);
    } else {
        for name in mode.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let provider = match name {
                "scigreat" => Provider::SciGreat,
                "easyscholar" => Provider::EasyScholar,
                _ => return Err(invalid_provider()),
            };
            if !order.contains(&provider) {
                order.push(provider);
            }
        }
        if order.is_empty() {
            return Err(invalid_provider());
        }
    }
    order.retain(|provider| usable_key(provider.key(config)));
    if order.is_empty() {
        return Err(ResearchError::InvalidInput(
            "使用 journal_rank 需要配置所选渠道的 SCIGREAT_API_KEY 或 EASYSCHOLAR_SECRET_KEY"
                .into(),
        ));
    }
    Ok(order)
}

/// 构造期刊评级渠道配置错误。
fn invalid_provider() -> ResearchError {
    ResearchError::InvalidInput(
        "期刊等级渠道只支持 auto、scigreat、easyscholar 或逗号分隔的优先级列表".into(),
    )
}

/// 排除空白、控制字符及预设占位密钥。
fn usable_key(raw: &str) -> bool {
    let key = raw.trim();
    !key.is_empty()
        && !key.chars().any(char::is_control)
        && !matches!(
            key.to_ascii_lowercase().as_str(),
            "your-api-key-here"
                | "your-scigreat-api-key-here"
                | "your-easyscholar-secret-key-here"
                | "your-elsevier-api-key-here"
                | "your-elsevier-inst-token-here"
                | "your-semantic-scholar-api-key-here"
                | "your-wfdata-app-key-here"
                | "you@example.org"
        )
}

/// 不将响应中的回显密钥写入缓存或徽章。
pub(super) fn contains_secret(text: &str, config: &RankConfig) -> bool {
    [config.scigreat_key.trim(), config.easyscholar_key.trim()]
        .into_iter()
        .filter(|key| usable_key(key))
        .any(|key| text.contains(key) || text.contains(&crate::discovery_cn::encode_query(key)))
}
