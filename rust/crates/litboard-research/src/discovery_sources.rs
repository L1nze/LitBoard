//! 可显式选择的文献发现来源与序列化名称。

use serde::{Deserialize, Serialize};

/// 支持的文献发现来源渠道。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiscoverySource {
    /// OpenAlex（原生 `W...` 身份）。
    OpenAlex,
    /// CrossRef DOI 注册库。
    Crossref,
    /// Semantic Scholar。
    SemanticScholar,
    /// Elsevier Scopus 授权检索。
    #[serde(alias = "elsevier")]
    Scopus,
    /// arXiv 预印本。
    Arxiv,
    /// PubMed 生物医学文献。
    Pubmed,
    /// Europe PMC 预印本。
    Preprints,
    /// 中国知网（CNKI）。
    Cnki,
    /// 万方数据。
    Wanfang,
    /// 维普（CQVIP）。
    Cqvip,
    /// PubScholar 公益学术平台。
    PubScholar,
}

impl DiscoverySource {
    /// 返回渠道的规范化小写名称。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenAlex => "openalex",
            Self::Crossref => "crossref",
            Self::SemanticScholar => "semanticscholar",
            Self::Scopus => "scopus",
            Self::Arxiv => "arxiv",
            Self::Pubmed => "pubmed",
            Self::Preprints => "preprints",
            Self::Cnki => "cnki",
            Self::Wanfang => "wanfang",
            Self::Cqvip => "cqvip",
            Self::PubScholar => "pubscholar",
        }
    }

    /// 解析公开的来源名称。
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "openalex" => Some(Self::OpenAlex),
            "crossref" => Some(Self::Crossref),
            "semantic_scholar" | "semanticscholar" | "s2" => Some(Self::SemanticScholar),
            "scopus" | "elsevier" => Some(Self::Scopus),
            "arxiv" => Some(Self::Arxiv),
            "pubmed" => Some(Self::Pubmed),
            "preprints" => Some(Self::Preprints),
            "cnki" | "知网" => Some(Self::Cnki),
            "wanfang" | "万方" => Some(Self::Wanfang),
            "cqvip" | "维普" => Some(Self::Cqvip),
            "pubscholar" => Some(Self::PubScholar),
            _ => None,
        }
    }
}
