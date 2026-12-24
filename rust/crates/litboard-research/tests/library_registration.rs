//! 登记只补缺、冲突回滚、索引访问计划和五万条增量验证。
use litboard_protocol::PaperSnapshot;
use litboard_research::{ResearchDb, ResearchWork, WorkQuery};
use rusqlite::Connection;
use serde_json::json;
use std::time::Instant;

/// 创建仅含测试题录的快照。
fn paper(id: &str, title: &str, doi: &str) -> PaperSnapshot {
    serde_json::from_value(json!({
        "id": id, "title": title, "doi": doi, "year": 2025, "authors":["A. Wang"],
        "abstract": "local evidence", "notes": "never expose", "url": "file:///not-shared"
    })).unwrap()
}

/// 重复 DOI、显式关联、OpenAlex 和批内重复均不写。
#[test]
fn registered_preserves_original_and_uses_identity_aliases() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = ResearchDb::open(dir.path()).unwrap();
    let existing = ResearchWork { id:"W555".into(), doi:"10.123/old".into(), title:"Original".into(),
        abstract_text:"original evidence".into(), ..Default::default() };
    db.upsert_works(std::slice::from_ref(&existing)).unwrap();
    let original = db.get_works(std::slice::from_ref(&existing.id)).unwrap().remove(0);
    let guard = Connection::open(dir.path().join("research.db")).unwrap();
    guard.execute_batch("CREATE TRIGGER no_edit BEFORE UPDATE ON works BEGIN SELECT RAISE(ABORT,'overwrite'); END;").unwrap();
    let mut oa = paper("pid1","From OA","");
    oa.openalex_id = "https://openalex.org/W555".into();
    let mut linked = paper("pid2","From ref","");
    linked.research_ids.push("W555".into());
    let rows = [oa, linked, paper("pid3","renamed","https://doi.org/10.123/OLD"),
        paper("pid4","A substantial title","10.321/New"), paper("pid5","Copy","10.321/new")];
    let result = db.register_missing(&rows).unwrap();
    assert_eq!((result.added,result.known), (1,4));
    assert_eq!(db.register_missing(&rows).unwrap().known, 5);
    drop(db);
    let db = ResearchDb::open(dir.path()).unwrap();
    let values = db.get_works(&["W555".into(),"local:pid4".into()]).unwrap();
    assert_eq!(values[0], original);
    assert!(values[1].page_url.is_empty());
    assert_eq!(values[1].evidence_providers.abstract_provider.as_deref(),Some("library"));
    assert_eq!(db.query_works(&WorkQuery { q:"substantial".into(), ..Default::default() }).unwrap().works.len(),1);
}

/// 区分同题不同年份、不同 DOI 与回收站条目。
#[test]
fn title_is_conservative_and_deleted_is_ignored() {
    let mut db = ResearchDb::open_in_memory().unwrap();
    let first = paper("first","多模态阅读与信息提取","10.9876/a");
    let mut second = paper("second","多模态阅读与信息提取","");
    let mut trash = paper("trash","ignored","");
    trash.deleted_at = Some(55);
    let rows = [first,second.clone(),trash,paper("third","多模态阅读与信息提取","10.9876/b")];
    let r = db.register_missing(&rows).unwrap();
    assert_eq!((r.added,r.known),(2,1));
    second.year = Some(2022);
    assert_eq!(db.register_missing(&[second]).unwrap().added,1);
    assert_eq!(db.stats().unwrap().total,3);
}

/// 中断一批登记时回滚题录和全文。
#[test]
fn failed_submission_is_atomic() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = ResearchDb::open(dir.path()).unwrap();
    let conn = Connection::open(dir.path().join("research.db")).unwrap();
    conn.execute_batch("CREATE TRIGGER block BEFORE INSERT ON works WHEN new.id='local:b' BEGIN SELECT RAISE(ABORT,'busy'); END;").unwrap();
    let batch = [paper("a","one",""),paper("b","two","")];
    assert!(db.register_missing(&batch).is_err());
    assert_eq!(db.stats().unwrap().total, 0);
    assert_eq!(conn.query_row("SELECT count(*) FROM works_fts",[],|r| r.get::<_,i64>(0)).unwrap(), 0);
    conn.execute_batch("DROP TRIGGER block").unwrap();
    assert_eq!(db.register_missing(&batch).unwrap().added, 2);
}

/// 宽库上重复检查与新增各一条，固定索引访问计划。
#[test]
fn indexed_insert_on_fifty_thousand_works() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = ResearchDb::open(dir.path()).unwrap();
    let conn = Connection::open(dir.path().join("research.db")).unwrap();
    conn.execute_batch("WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<50000)
        INSERT INTO works(id,doi,title,title_norm,year,created_at,updated_at)
        SELECT 'W'||n,'10.7777/'||n,'Paper '||n,'paper '||n,2025,1,1 FROM seq;
        INSERT INTO works_fts(work_id,title) SELECT id,title FROM works;").unwrap();
    for condition in ["id='W50000'", "doi='10.7777/50000'", "title_norm='paper 50000'"] {
        let plan = format!("EXPLAIN QUERY PLAN SELECT id FROM works WHERE {condition} LIMIT 2");
        let detail:String = conn.query_row(&plan, [], |r| r.get(3)).unwrap();
        assert!(detail.contains("SEARCH") && detail.contains("INDEX"), "{detail}");
    }
    let existing = paper("existing","Other","10.7777/50000");
    let new = paper("new","New incremental study","10.7777/50001");
    let start = Instant::now();
    assert_eq!(db.register_missing(&[existing]).unwrap().known,1);
    let checked = start.elapsed();
    let start = Instant::now();
    assert_eq!(db.register_missing(&[new]).unwrap().added,1);
    eprintln!("50k existing={checked:?} insert={:?}", start.elapsed());
    assert_eq!(db.stats().unwrap().total,50_001);
}

/// 读完题录后来源失效，候选、别名和 FTS 都应回滚。
#[test]
fn stale_work_is_rolled_back_before_catalog_commit() {
    let mut db=ResearchDb::open_in_memory().unwrap();
    let calls=std::cell::Cell::new(0);
    let batch=[paper("a","A paper about text extraction","10.555/a")];
    let result=db.register_if_current(&batch,||{
        calls.set(calls.get()+1);
        calls.get()==1
    }).unwrap();
    assert_eq!(result,None);
    assert_eq!(db.stats().unwrap().total,0);
    assert!(db.find_by_ext_id("doi","10.555/a").unwrap().is_none());
    assert_eq!(db.register_missing(&batch).unwrap().added,1);
    let query=WorkQuery {q:"extraction".into(),..Default::default()};
    assert_eq!(db.query_works(&query).unwrap().works.len(),1);
}
