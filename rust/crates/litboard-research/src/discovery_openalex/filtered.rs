//! LitMCP 四种元数据检索入口，共用调研题录规范化及语义授权。

#[path = "filtered/filters.rs"]
mod filters;
#[path = "filtered/ids.rs"]
mod ids;
#[path = "filtered/request.rs"]
mod request;

use super::{
    CancelToken, DiscoveryReport, DiscoverySource, LiveDiscoveryClient, ResearchError,
    ResearchWork, SourceFetchStatus, Value, cancel_error, semantic_permit,
};
use crate::discovery_live::coverage::FetchedSource;
use crate::discovery::MergedCandidate;
use filters::Topic;
use std::collections::HashSet;

impl LiveDiscoveryClient {
    /// 查询 LitMCP 的 OpenAlex 题录和覆盖。
    pub fn search_openalex_filtered(
        &self,
        name: &str,
        args: &Value,
        cancel: &CancelToken,
    ) -> Result<DiscoveryReport, ResearchError> {
        cancel.check().map_err(cancel_error)?;
        let fetched = match name {
            "search_ids" => ids::search(self, args, cancel)?,
            "search_keyword" | "search_semantic" | "search_chinese" => {
                let topic = Topic::parse(name, args)?;
                self.search_topic(name, &topic, cancel)?
            }
            _ => return Err(invalid("未知 OpenAlex 检索入口")),
        };
        cancel.check().map_err(cancel_error)?;
        Ok(report(fetched))
    }

    /// 按语义授权或中文精确命中规则执行主题检索。
    fn search_topic(
        &self,
        name: &str,
        topic: &Topic,
        cancel: &CancelToken,
    ) -> Result<FetchedSource, ResearchError> {
        if name == "search_semantic" {
            self.check_semantic_query(&topic.query)?;
            let _permit = semantic_permit(cancel)?;
            return self.topic_rows(topic, "search.semantic", cancel);
        }
        if name == "search_chinese" && topic.page == 1 {
            let mut exact = self.chinese_exact(topic, cancel)?;
            if exact.works.is_empty() {
                let broad = self.topic_rows(topic, "search", cancel)?;
                exact.coverage.include(broad.coverage);
                exact.works = broad.works;
            }
            return Ok(exact);
        }
        self.topic_rows(topic, "search", cancel)
    }

    /// 合并主题筛选参数与搜索词并请求题录。
    fn topic_rows(
        &self,
        topic: &Topic,
        key: &str,
        cancel: &CancelToken,
    ) -> Result<FetchedSource, ResearchError> {
        let mut params = topic.params();
        if !topic.query.is_empty() {
            params.push((key, topic.query.clone()));
        }
        self.filtered_rows(&params, cancel)
    }

    /// 仅明确的空结果允许回退，保留标题命中的优先顺序。
    fn chinese_exact(
        &self,
        topic: &Topic,
        cancel: &CancelToken,
    ) -> Result<FetchedSource, ResearchError> {
        let phrase = topic.query.replace(',', " ");
        let phrase = phrase.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut fetched = FetchedSource::default();
        let mut seen = HashSet::new();
        for field in ["title.search", "abstract.search"] {
            let filter = format!("{field}:{phrase},{}", topic.filter);
            let rows = self.filtered_rows(
                &[
                    ("filter", filter),
                    ("sort", "cited_by_count:desc".into()),
                    ("page", "1".into()),
                    ("per_page", "100".into()),
                ],
                cancel,
            )?;
            fetched.works.extend(rows.works.into_iter().filter(|work| seen.insert(work.id.clone())));
            fetched.coverage.include(rows.coverage);
        }
        Ok(fetched)
    }
}

/// 构造 OpenAlex 过滤检索输入错误。
fn invalid(message: &str) -> ResearchError {
    ResearchError::InvalidInput(message.into())
}

/// 按 OpenAlex 作品编号去重。
fn report(fetched: FetchedSource) -> DiscoveryReport {
    let source = DiscoverySource::OpenAlex;
    let mut seen = HashSet::new();
    let returned = fetched.works.len();
    let candidates: Vec<_> = fetched.works
        .into_iter()
        .filter(|w| seen.insert(w.id.clone()))
        .map(|work| MergedCandidate {
            work,
            found_in: vec![source],
        })
        .collect();
    let status = SourceFetchStatus {
        coverage: fetched.coverage,
        source,
        count: returned,
        error: None,
        browser_url: None,
        issue: None,
    };
    DiscoveryReport {
        candidates,
        statuses: vec![status],
    }
}
