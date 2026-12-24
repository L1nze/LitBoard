//! 学术源单次取回中的可验证扫描范围。

use super::ResearchWork;

/// 上游扫描覆盖。服务未报告的字段保持未知。
#[derive(Clone, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceCoverage {
    /// 实际扫过的结果页。
    pub pages_scanned: Option<usize>,
    /// 上游当前页出现的原始记录数。
    pub records_scanned: Option<usize>,
    /// 上游给出的结果总数。
    pub upstream_total: Option<usize>,
    /// 是否有证据表明已扫描全部结果。
    pub exhausted: Option<bool>,
}

impl SourceCoverage {
    /// 构造受限的一页扫描，按上游总数或下一页标记判定完整性。
    pub(crate) fn page(records: usize, total: Option<usize>, has_next: Option<bool>) -> Self {
        let more = has_next == Some(true) || total.is_some_and(|total| records < total);
        let exhausted = (total.is_some() || has_next.is_some()).then_some(!more);
        Self { pages_scanned: Some(1), records_scanned: Some(records), upstream_total: total, exhausted }
    }

    /// 多次独立取回可合计扫描量，来源总量可能重叠。
    pub(crate) fn include(&mut self, other: Self) {
        if self.pages_scanned.is_none() { *self = other; return; }
        self.pages_scanned = self.pages_scanned.zip(other.pages_scanned).map(|(a,b)|a.saturating_add(b));
        self.records_scanned = self.records_scanned.zip(other.records_scanned).map(|(a,b)|a.saturating_add(b));
        self.upstream_total = match (self.upstream_total, other.upstream_total) {
            (Some(0), total) | (total, Some(0)) => total,
            _ => None,
        };
        self.exhausted = match (self.exhausted, other.exhausted) {
            (Some(false), _) | (_, Some(false)) => Some(false),
            (Some(true), Some(true)) => Some(true),
            _ => None,
        };
    }
}

#[derive(Debug, Default)]
pub(crate) struct FetchedSource {
    pub(crate) works: Vec<ResearchWork>,
    pub(crate) coverage: SourceCoverage,
}

/// 读取可信的上游计数，兼容字符串整数。
pub(crate) fn count(value: &serde_json::Value) -> Option<usize> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok()).and_then(|n| usize::try_from(n).ok())
}
