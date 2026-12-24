//! Electron v1.1.0 查询语法、字段及 Unicode 合成回归。

use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_query::{
    QueryContext, QueryEntity, matches_entity_query, matches_query, parse_query, plain_score,
    plain_terms,
};
use serde_json::json;

/// 加载旧版查询兼容性合成测试数据。
fn fixture() -> serde_json::Value {
    serde_json::from_str(include_str!("fixtures/electron_query.json")).unwrap()
}

/// 解析测试查询并判断指定文献是否匹配。
fn matches(paper: &PaperSnapshot, ctx: &QueryContext<'_>, query: &str) -> bool {
    matches_query(&parse_query(query).unwrap(), paper, ctx)
}

/// 验证旧版字段、日期、计数及附件组查询结果。
#[test]
fn old_query_fields_dates_counts_and_attachment_groups() {
    let f = fixture();
    let ws: WorkspaceSnapshot = serde_json::from_value(f["workspace"].clone()).unwrap();
    let ctx = QueryContext {
        folders: &ws.folders,
        notes: &ws.notes,
    };
    for (key, expected) in [("matching", true), ("nonmatching", false)] {
        for query in f[key].as_array().unwrap() {
            let query = query.as_str().unwrap();
            assert_eq!(matches(&ws.papers[0], &ctx, query), expected, "{query}");
        }
    }
}

/// 验证非法查询被拒绝且引号内布尔词按字面匹配。
#[test]
fn invalid_query_syntax_is_rejected_before_filtering() {
    for query in fixture()["invalid"].as_array().unwrap() {
        assert!(parse_query(query.as_str().unwrap()).is_err(), "{query}");
    }
    let paper: PaperSnapshot =
        serde_json::from_str(r#"{"id":"p","title":"A literal AND keyword"}"#).unwrap();
    assert!(matches(
        &paper,
        &QueryContext {
            folders: &[],
            notes: &[]
        },
        "\"AND\""
    ));
}

/// 构造指定标题和摘要的相关度测试文献。
fn rank_paper(id: &str, title: &str, abstract_text: &str) -> PaperSnapshot {
    serde_json::from_value(json!({"id":id,"title":title,"abstract":abstract_text})).unwrap()
}

/// 验证标题命中得分高于摘要且缺词时无得分。
#[test]
fn title_rank_precedes_abstract() {
    let title = rank_paper(
        "title",
        "Robust SOH estimation for batteries",
        "battery study",
    );
    let abstract_hit = rank_paper(
        "abstract",
        "Battery management system",
        "SOH estimation method",
    );
    let ctx = QueryContext {
        folders: &[],
        notes: &[],
    };
    let terms = plain_terms("soh estimation").unwrap();
    assert!(
        plain_score(&title, &ctx, &terms).unwrap()
            > plain_score(&abstract_hit, &ctx, &terms).unwrap()
    );
    assert!(
        plain_score(
            &rank_paper("miss", "Battery estimation method", ""),
            &ctx,
            &terms
        )
        .is_none()
    );
}

/// 验证批注布尔组条件必须在同一对象内成立。
#[test]
fn entity_groups_use_same_object() {
    let ctx = QueryContext {
        folders: &[],
        notes: &[],
    };
    let mut p = rank_paper("p", "Paper", "");
    p.authors = vec!["Smith".into()];
    p.pdf_annotations = serde_json::from_value(json!([
        {"id":"a1","type":"highlight","color":"#ffd400","text":"hello","position":{"pageIndex":0},"createdAt":1,"updatedAt":1},
        {"id":"a2","type":"highlight","color":"#5aa9ff","text":"world","position":{"pageIndex":1},"createdAt":1,"updatedAt":1}
    ])).unwrap();
    let ast = parse_query("author:Smith ann(color:#ffd400 OR text:world)").unwrap();
    assert!(p.pdf_annotations.iter().all(|a| matches_entity_query(
        &ast,
        &p,
        &ctx,
        QueryEntity::Annotation(a)
    )));
    assert!(!matches(&p, &ctx, "ann(color:#ffd400 text:world)"));
}
