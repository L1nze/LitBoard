//! LitBoard 调研库、多源文献去重发现、网页抓取结构化与引文图分析引擎。

#![forbid(unsafe_code)]

pub mod acquisition;
pub mod db;
pub mod catalog_query;
pub mod abstract_store;
mod db_ops;
mod db_write;
pub mod discovery;
mod discovery_cn;
pub use discovery_cn::page as chinese_page;
pub mod discovery_live;
mod discovery_merge;
pub mod error;
pub mod favorite_index;
pub mod graph;
pub mod graph_metrics;
pub mod graph_query;
pub mod models;
pub mod normalize;
pub mod quality;
pub mod schema;
pub mod shared_db;
pub mod webfetch;

pub use db::ResearchDb;
pub use discovery::{
    DiscoverySource, MergedCandidate, merge_discovery_results, normalize_chinese_work,
    normalize_crossref_work, normalize_openalex_work, normalize_s2_work,
};
pub use discovery_cn::{AutocompleteEntity, contains_cjk};
pub use discovery_live::{DiscoveryQuery, DiscoveryReport, LiveDiscoveryClient, SourceFetchStatus};
pub use error::ResearchError;
pub use shared_db::SharedResearchDb;
pub use favorite_index::{FavoriteIndexCache, FavoritePaperRef};
pub use graph::{CitationGraph, GraphBuildOptions, GraphEdge, GraphMeta, GraphNode, build_citation_graph};
pub use graph_metrics::{
    DegreeMaps, betweenness_bridges, degree_maps, detect_communities, page_rank,
};
pub use models::{
    AuthorEntry, EvidenceProviders, ExtId, FulltextWindow, QueryResult,
    ResearchStats, ResearchWork, UpsertOutcome,
    WorkQuery, WorkTextPatch,
};
pub use normalize::{
    abstract_from_inverted_index,
    ext_ids_for_work, normalize_chinese_id, normalize_doi, normalize_title_key, openalex_work_id,
};
pub use webfetch::{
    StructuredWebFetch, TruncationInfo, WebSearchItem, normalize_web_search_response,
    parse_web_fetch_response, work_from_web_item,
};
