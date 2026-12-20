//! 主机白名单策略：边界精确后缀匹配与公开学术域默认清单。

use crate::error::NetError;

/// 默认公开学术域名后缀表（对照 `js/webfetch.js`）。
const ACADEMIC_DOMAINS: &[&str] = &[
    "doi.org",
    "arxiv.org",
    "pmc.ncbi.nlm.nih.gov",
    "europepmc.org",
    "biorxiv.org",
    "medrxiv.org",
    "osf.io",
    "zenodo.org",
    "figshare.com",
    "hal.science",
    "aclanthology.org",
    "openreview.net",
    "plos.org",
    "nature.com",
    "science.org",
    "sciencedirect.com",
    "springer.com",
    "link.springer.com",
    "wiley.com",
    "onlinelibrary.wiley.com",
    "tandfonline.com",
    "sagepub.com",
    "ieee.org",
    "ieeexplore.ieee.org",
    "acm.org",
    "dl.acm.org",
    "apa.org",
    "cambridge.org",
    "oup.com",
    "academic.oup.com",
    "jstor.org",
    "semanticscholar.org",
    "openalex.org",
    "core.ac.uk",
    "base-search.net",
    "ssrn.com",
    "researchgate.net",
    "scielo.org",
    "arxiv-sanity.com",
    "cnki.net",
    "cnki.com.cn",
    "wanfangdata.com.cn",
    "cqvip.com",
    "pubscholar.cn",
];

/// 默认公开学术机构顶级域后缀表。
const ACADEMIC_TLDS: &[&str] = &[
    ".edu", ".ac.uk", ".edu.cn", ".ac.jp", ".edu.au", ".ac.kr", ".edu.hk", ".ac.cn", ".gov",
];

/// 主机白名单策略，支持精确域/子域边界匹配和 TLD 后缀匹配。
#[derive(Debug, Clone, Default)]
pub struct HostWhitelist {
    domains: Vec<String>,
    tld_suffixes: Vec<String>,
}

impl HostWhitelist {
    /// 创建一个空白名单（不放行任何主机）。
    pub fn empty() -> Self {
        Self::default()
    }

    /// 使用指定允许域名列表构造白名单。
    pub fn from_domains<I, S>(domains: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let domains = domains
            .into_iter()
            .map(|d| d.into().trim().to_ascii_lowercase())
            .filter(|d| !d.is_empty())
            .collect();
        Self { domains, tld_suffixes: Vec::new() }
    }

    /// 构造默认公开学术域白名单。
    pub fn academic_defaults() -> Self {
        Self {
            domains: ACADEMIC_DOMAINS.iter().map(|s| (*s).to_string()).collect(),
            tld_suffixes: ACADEMIC_TLDS.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    /// 追加单个允许域名。
    pub fn allow_domain(&mut self, domain: impl Into<String>) {
        let norm = domain.into().trim().to_ascii_lowercase();
        if !norm.is_empty() && !self.domains.contains(&norm) {
            self.domains.push(norm);
        }
    }

    /// 判断给定主机名是否在白名单内（避免 `evilcambridge.org` 误匹配）。
    pub fn is_allowed(&self, host: &str) -> bool {
        let norm = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if norm.is_empty() {
            return false;
        }
        if self.domains.iter().any(|d| domain_matches(&norm, d)) {
            return true;
        }
        self.tld_suffixes.iter().any(|tld| tld_matches(&norm, tld))
    }

    /// 校验主机名，不在白名单内时返回 `NetError::HostNotAllowed`。
    pub fn check(&self, host: &str) -> Result<(), NetError> {
        if self.is_allowed(host) {
            Ok(())
        } else {
            Err(NetError::HostNotAllowed(host.to_string()))
        }
    }
}

/// 域名边界精确匹配：`cambridge.org` 匹配自身或 `*.cambridge.org`。
fn domain_matches(host: &str, allowed: &str) -> bool {
    if host == allowed {
        return true;
    }
    host.strip_suffix(allowed).is_some_and(|prefix| prefix.ends_with('.'))
}

/// 机构顶级域后缀匹配，确保前缀非空且不匹配裸 TLD。
fn tld_matches(host: &str, tld: &str) -> bool {
    host.strip_suffix(tld).is_some_and(|prefix| !prefix.is_empty())
}
