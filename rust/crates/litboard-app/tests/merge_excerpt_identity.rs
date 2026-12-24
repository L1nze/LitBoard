//! 题录身份、手工合并回链和标签迁移的隔离回归。

use litboard_app::{AppState, excerpt_sync::{ExcerptMeta, build_excerpt_block, parse_excerpts}};
use litboard_library::WorkspaceService;
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_sync::{SyncMode, SyncPlanInput, create_sync_plan};
use litboard_types::PaperId;
use litboard_ui::{AgentAction, GovAction, UiAction};
use serde_json::{Value, json};
use std::path::Path;

/// 打开完全隔离的测试库。
fn service(root: &Path) -> WorkspaceService {
    WorkspaceService::open(root, root).unwrap()
}

/// 读取新连接中的持久化快照。
fn snapshot(root: &Path) -> WorkspaceSnapshot {
    service(root).workspace().clone()
}

/// 构造首条题录的不同 DOI。
fn reference(format: &str, name: &str) -> String {
    match format {
        "bib" => format!("@article{{{name},title={{{name}}},doi={{10.1000/{name}}}}}"),
        "ris" => format!("TY  - JOUR\nTI  - {name}\nDO  - 10.1000/{name}\nER  - \n"),
        _ => json!([{"id":name,"title":name,"DOI":format!("10.1000/{name}")}]).to_string(),
    }
}

/// 通过真实文件导入并重开数据库。
fn first_paper(format: &str, name: &str) -> WorkspaceSnapshot {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let file = root.join(format!("item.{format}"));
    std::fs::write(&file, reference(format, name)).unwrap();
    let mut app = AppState::open_library(root, root).unwrap();
    assert!(app.import_local_files(&[file]).contains("新增 1 篇"));
    drop(app);
    snapshot(root)
}

/// 独立库同格式首条不会因主键相撞触发同步冲突。
#[test]
fn independent_libraries_have_two_distinct_sync_entities() {
    for format in ["bib", "ris", "json"] {
        let local = first_paper(format, "alpha");
        let remote = first_paper(format, "beta");
        assert_ne!(local.papers[0].id, remote.papers[0].id);
        let plan = create_sync_plan(&SyncPlanInput{local, remote, base:None, mode:SyncMode::Sync,
            pins:Default::default(), now:1234, remote_etag:None});
        assert!(plan.conflicts.is_empty(), "{format}");
        assert!(!plan.requires_resolution, "{format}");
        assert_eq!(plan.entities.len(), 2, "{format}");
    }
}

/// 同一个库的两个旧快照并发追加互不覆盖。
#[test]
fn concurrent_reference_creation_preserves_both_records() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut left = service(root);
    let mut right = service(root);
    left.append_references("bib", &reference("bib", "alpha"), None).unwrap();
    right.append_references("bib", &reference("bib", "beta"), None).unwrap();
    left.save_incremental().unwrap().into_result().unwrap();
    right.save_incremental().unwrap().into_result().unwrap();
    let saved = snapshot(root);
    assert_eq!(saved.papers.len(), 2);
    assert_ne!(saved.papers[0].id, saved.papers[1].id);
}

/// 生成可打开的合成PDF文件。
fn sample(root: &Path, name: &str) -> String {
    let path = root.join(format!("{name}.pdf"));
    let page = SamplePageSpec::new(480., 640., &[name]);
    std::fs::write(&path, build_sample_pdf(name, &[page], &[])).unwrap();
    path.to_string_lossy().into_owned()
}

/// 构造待合并条目和同标识批注。
fn duplicate(id: &str, attachments: Value, ann_att: &str, time: i64) -> Value {
    json!({"id":id,"title":format!("Paper {id}"),"doi":"10.1000/merge",
        "updatedAt":time,"addedAt":5,"attachments":attachments,
        "pdfAnnotations":[{"id":"ann","attachmentId":ann_att,"type":"highlight",
          "color":"#ffed00","text":"Passage","comment":format!("note-{time}"),
          "position":{"pageIndex":0,"rects":[[10,10,20,20]]},"createdAt":1,"updatedAt":time}]})
}

/// 生成兼容新旧格式的标准摘录。
fn excerpt(paper: &str, attachment: &str, time: i64) -> String {
    let meta = ExcerptMeta {v:1,paper_id:paper.into(), attachment_id:attachment.into(),
        annotation_id:"ann".into(),page_index:Some(0),source_updated_at:Some(time),..Default::default()};
    build_excerpt_block(&meta, "Passage", &format!("note-{time}"))
}

/// 构造HTML实体转义的旧摘录及原文链接。
fn escaped_excerpt() -> String {
    "<p>&lt;!--lbex {&quot;paperId&quot;:&quot;C&quot;,&quot;attachmentId&quot;:&quot;main&quot;,&quot;annotationId&quot;:&quot;ann&quot;,&quot;custom&quot;:7} --&gt;</p>\n<a href=\"litboard://open/paper/C?attachment=main&amp;annotation=ann&amp;page=1\">旧链接</a>".into()
}

/// 写入两个同指纹副本与一份不同PDF。
fn seed_merge(root: &Path) {
    let a = sample(root, "main");
    let c = sample(root, "extra");
    let shared = "a".repeat(64);
    let papers = [
        duplicate("A", json!([{"id":"main","kind":"pdf","path":a,"fingerprint":shared},
            {"id":"alias","kind":"pdf","path":a,"fingerprint":shared}]), "alias", 10),
        duplicate("B", json!([{"id":"copy","kind":"pdf","path":a,"fingerprint":shared}]), "copy", 20),
        duplicate("C", json!([{"id":"main","kind":"pdf","path":c,"fingerprint":"b".repeat(64)}]), "main", 30),
    ];
    let ws = json!({"papers":papers,"notes":merge_notes()});
    service(root).replace_all(serde_json::from_value(ws).unwrap()).unwrap();
}

/// 构造跨文献、主题、HTML及已删笔记。
fn merge_notes() -> Value {
    json!([
        {"id":"base","paperId":"A","content":excerpt("A","alias",10),"createdAt":1,"updatedAt":1},
        {"id":"linked","paperId":"B","content":format!("{}\n\n{}",excerpt("B","copy",20),excerpt("C","main",30)),
         "sourceMarkdown":excerpt("C","main",30),"createdAt":2,"updatedAt":2},
        {"id":"topic","content":format!("{}\n\n[旧链接](litboard://open/paper/C?annotation=ann&page=1)",excerpt("C","main",30)),"sourceHtml":escaped_excerpt(),"createdAt":3,"updatedAt":3},
        {"id":"html","content":escaped_excerpt(),"format":"richtext","createdAt":4,"updatedAt":4},
        {"id":"deleted","paperId":"B","content":excerpt("B","copy",20),"createdAt":5,"updatedAt":5,"deletedAt":6},
    ])
}

/// 验证全库摘录定位、批注归属及撤销重做。
#[test]
fn merge_redirects_all_notes_and_preserves_newest_annotation() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    seed_merge(root);
    let before = snapshot(root);
    let mut app = AppState::open_library(root, root).unwrap();
    app.dispatch(UiAction::Governance(GovAction::MergeDedupeGroup {
        keep_id: PaperId::new("A").unwrap(), dup_ids: ["B","C"].map(|id| PaperId::new(id).unwrap()).to_vec(),
    }));
    let after = snapshot(root);
    assert_merged_notes(&after);
    assert_merged_annotations(&after);
    assert_roundtrip(root, &mut app, &before, &after);
    verify_jump(root, &after);
}

/// 核对真实附件及批注归属。
fn assert_merged_annotations(ws: &WorkspaceSnapshot) {
    let kept = keeper(ws);
    assert_eq!(kept.attachments.len(), 2);
    assert_eq!(kept.attachments[0].id.as_str(), "main");
    assert_eq!(kept.pdf_annotations.len(), 2);
    let main = kept.pdf_annotations.iter().find(|a| a.attachment_id == "main").unwrap();
    assert_eq!(main.comment, "note-20");
    assert_eq!(main.updated_at, 20);
    let extra = kept.pdf_annotations.iter().find(|a| a.attachment_id != "main").unwrap();
    assert_ne!(extra.id, main.id);
    assert_eq!(extra.comment, "note-30");
}

/// 核对所有格式和归属的摘录均指向实际批注。
fn assert_merged_notes(ws: &WorkspaceSnapshot) {
    let kept = keeper(ws);
    for note in ws.notes.iter().filter(|n| n.id != "html") {
        assert_ne!(note.paper_id,"B");
        let excerpts = parse_excerpts(&note.content);
        assert!(!excerpts.is_empty());
        for ex in excerpts {
            assert_eq!(ex.meta.paper_id,"A");
            let ann = kept.pdf_annotations.iter().find(|a| a.id == ex.meta.annotation_id).unwrap();
            assert_eq!(ann.attachment_id, ex.meta.attachment_id);
            assert!(note.content.contains(&format!("litboard://paper/A?page=1&ann={}&attachment={}",ann.id,ann.attachment_id)));
        }
    }
    let extra = kept.pdf_annotations.iter().find(|a| a.attachment_id != "main").unwrap();
    let html = &ws.notes.iter().find(|n| n.id == "html").unwrap().content;
    assert!(html.contains("&quot;paperId&quot;:&quot;A&quot;"));
    assert!(html.contains("&quot;custom&quot;:7"));
    assert!(html.contains(&format!("litboard://open/paper/A?attachment={}&amp;annotation={}&amp;page=1", extra.attachment_id, extra.id)));
    let topic = ws.notes.iter().find(|n| n.id == "topic").unwrap();
    assert_eq!(topic.source_html.as_ref().unwrap(), html);
    assert!(topic.content.contains(&format!("litboard://open/paper/A?annotation={}&page=1&attachment={}", extra.id, extra.attachment_id)));
    let linked = ws.notes.iter().find(|n| n.id == "linked").unwrap();
    let source = &parse_excerpts(linked.source_markdown.as_deref().unwrap())[0].meta;
    assert_eq!(source.paper_id, "A");
    assert_eq!(source.attachment_id, extra.attachment_id);
    assert_eq!(source.annotation_id, extra.id);
    assert!(ws.notes.iter().find(|n| n.id == "deleted").unwrap().deleted_at.is_some());
}

/// 取出保留的文献记录。
fn keeper(ws: &WorkspaceSnapshot) -> &PaperSnapshot {
    ws.papers.iter().find(|p| p.id.as_str() == "A").unwrap()
}

/// 点击真实正文链接，验证阅读器打开重编号附件。
fn verify_jump(root: &Path, ws: &WorkspaceSnapshot) {
    let topic = ws.notes.iter().find(|n| n.id == "topic").unwrap();
    let excerpt = &parse_excerpts(&topic.content)[0].meta;
    let link = topic.content.split("[↩ 定位原文](").nth(1).unwrap().split(')').next().unwrap();
    let mut reopened = AppState::open_library(root, root).unwrap();
    let fx = reopened.dispatch(UiAction::Agent(AgentAction::JumpToLitboardLink(link.into())));
    assert_eq!(reopened.view.reader_tabs.len(), 1, "{:?}", fx.toast);
    assert_eq!(reopened.view.reader_tabs[0].paper_id.as_str(), "A");
    assert_eq!(reopened.view.reader_tabs[0].attachment_id, excerpt.attachment_id);
}

/// 一次撤销及重做恢复全部持久化实体。
fn assert_roundtrip(root: &Path, app: &mut AppState, before: &WorkspaceSnapshot, after: &WorkspaceSnapshot) {
    app.dispatch(UiAction::Undo);
    assert_eq!(&snapshot(root), before);
    app.dispatch(UiAction::Redo);
    assert_eq!(&snapshot(root), after);
}

/// 回收站标签治理及颜色迁移支持一次撤销重做。
#[test]
fn tag_merge_rename_and_delete_apply_to_trash() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64;
    let ws = json!({"papers":[{"id":"active","tags":["x","y"]},{"id":"trash","tags":["x","y","obsolete"],"deletedAt":now}],
        "tagColorRecords":[{"tag":"x","color":"#112233","updatedAt":1},{"tag":"y","color":"#556677","updatedAt":2}]});
    service(root).replace_all(serde_json::from_value(ws).unwrap()).unwrap();
    let mut app = AppState::open_library(root, root).unwrap();
    let before = snapshot(root);
    app.dispatch(UiAction::Governance(GovAction::MergeTags {sources:vec!["x".into(),"y".into()],target:"z".into()}));
    let merged = snapshot(root);
    assert_eq!(merged.tag_colors.get("z").unwrap(), "#556677");
    assert!(!merged.tag_colors.contains_key("x") && !merged.tag_colors.contains_key("y"));
    assert_roundtrip(root, &mut app, &before, &merged);
    app.dispatch(UiAction::Governance(GovAction::RenameTag {from:"z".into(),to:"renamed".into()}));
    app.dispatch(UiAction::Governance(GovAction::DeleteTag("obsolete".into())));
    app.dispatch(UiAction::RestorePaper(PaperId::new("trash").unwrap()));
    let after = snapshot(root);
    assert!(after.papers.iter().all(|p| p.deleted_at.is_none() && p.tags == ["renamed"]));
    assert_eq!(after.tag_colors.get("renamed").unwrap(), "#556677");
}
