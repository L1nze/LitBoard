//! 调研目录 SQL、统计与选中文献的隔离回归。

use litboard_net::CancelToken;
use litboard_research::{ResearchDb, ResearchWork};
use litboard_research::catalog_query::CATALOG_OUTPUT_BYTES;
use serde_json::Value;
use std::time::{Duration, Instant};

/// 批量写入合成文献以准备调研目录查询。
fn seed(db: &mut ResearchDb, count: usize) {
    let papers: Vec<_> = (0..count).map(|n| ResearchWork {
        id: format!("W{n:04}"), title: format!("锂电池极耳 {n}"), doi: format!("10.1000/catalog-{n}"),
        year: Some(2020 + (n % 3) as i32), source_name: "Test Journal".into(), abstract_text: "电化学传感器".into(),
        concepts: vec!["电池".into()], is_oa: n % 2 == 0, cited_by: n as i64, ..Default::default()
    }).collect();
    db.upsert_works(&papers).unwrap();
}

/// 通过调研目录只读接口执行分页SQL查询。
fn sql(db: &ResearchDb, query: &str, limit: usize, offset: usize) -> Value {
    db.catalog_reader(&CancelToken::new()).unwrap().query(query,limit,offset).unwrap()
}

/// 验证中文全文检索、只读SQL语法及表结构查询。
#[test]
fn query_ftscjk_sql_features_and_schema() {
    let root = tempfile::tempdir().unwrap();
    let mut db = ResearchDb::open(root.path()).unwrap();
    seed(&mut db,3);
    db.upsert_fulltext("W0000", "三维传热模型正文").unwrap();
    let rows = sql(&db,"SELECT w.id, bm25(works_fts) AS score FROM works_fts JOIN works w ON w.id=works_fts.work_id WHERE works_fts MATCH cjk_fts('传热模型') ORDER BY score,w.id",20,0);
    assert_eq!(rows["rows"][0]["id"],"W0000");
    let rows = sql(&db,"SELECT id FROM works WHERE cjk_contains(title,'锂电池 极耳') ORDER BY id",20,0);
    assert_eq!(rows["returned"],3);
    let rows = sql(&db,"WITH picked AS (SELECT id,year FROM works) SELECT year,count(*) AS n,row_number() OVER(ORDER BY year) AS rank FROM picked GROUP BY year ORDER BY year",20,0);
    assert_eq!(rows["returned"],3);
    assert!(sql(&db,"PRAGMA table_info(works)",100,0)["rows"].as_array().unwrap().iter().any(|r| r["name"]=="doi"));
    assert!(sql(&db,"SELECT name FROM sqlite_master WHERE type='table'",100,0)["rows"].as_array().unwrap().iter().any(|r| r["name"]=="works"));
    assert_eq!(sql(&db,"SELECT value FROM works,json_each(concepts_json) ORDER BY works.id",10,0)["returned"],3);
    assert!(sql(&db,"EXPLAIN QUERY PLAN SELECT id FROM works WHERE year=2020",20,0)["returned"].as_u64().unwrap()>0);
    assert_eq!(sql(&db,"-- prefix\nSELECT ';DELETE FROM works' AS literal; -- suffix",20,0)["rows"][0]["literal"],";DELETE FROM works");
    assert!(db.catalog_reader(&CancelToken::new()).unwrap().query("SELECT work_id FROM works_fts WHERE works_fts MATCH cjk_fts('极耳')",20,0).is_err());
}

/// 验证恶意SQL受阻且目录和外部数据库保持可用。
#[test]
fn query_rejects_hostile_sql_and_reader_survives() {
    let root = tempfile::tempdir().unwrap();
    let mut db = ResearchDb::open(root.path()).unwrap();
    seed(&mut db,1);
    let rogue = rusqlite::Connection::open(root.path().join("research.db")).unwrap();
    rogue.execute_batch("CREATE TABLE private_probe(secret TEXT); INSERT INTO private_probe VALUES('isolated secret')").unwrap();
    let other = root.path().join("other.sqlite");
    let external = rusqlite::Connection::open(&other).unwrap();
    external.execute_batch("CREATE TABLE probe(value TEXT); INSERT INTO probe VALUES('outside')").unwrap();
    let mut reader = db.catalog_reader(&CancelToken::new()).unwrap();
    let attach = format!("ATTACH DATABASE '{}' AS outside",other.to_string_lossy().replace('\'',"''"));
    let vacuum = format!("VACUUM INTO '{}'",root.path().join("copy.sqlite").to_string_lossy().replace('\'',"''"));
    for statement in ["SELECT id FROM works; DELETE FROM works", "SELECT 1; SELECT 2", "WITH c AS (SELECT 1) DELETE FROM works",
        "WITH RECURSIVE c(x) AS(SELECT 1 UNION ALL SELECT x+1 FROM c) SELECT * FROM c", "WITH c(x) AS(SELECT 1 UNION ALL SELECT x+1 FROM c) SELECT * FROM c",
        "SELECT load_extension('fake')", "SELECT readfile('outside')", "SELECT writefile('outside','bad')", "PRAGMA query_only=OFF",
        "PRAGMA database_list", "PRAGMA table_info(private_probe)", "SELECT * FROM private_probe", "SELECT * FROM works_fts_data",
        "WITH hidden AS (SELECT * FROM works_fts_data) SELECT count(*) FROM hidden", "SELECT * FROM pragma_database_list", "SELECT ?1", &attach, &vacuum] {
        assert!(reader.query(statement,20,0).is_err(),"accepted {statement}");
        assert_eq!(reader.query("SELECT count(*) AS n FROM works",20,0).unwrap()["rows"][0]["n"],1);
    }
    assert!(!root.path().join("copy.sqlite").exists());
    assert_eq!(external.query_row("SELECT value FROM probe", [], |r| r.get::<_,String>(0)).unwrap(),"outside");
    assert_eq!(rogue.query_row("SELECT count(*) FROM works", [], |r| r.get::<_,i64>(0)).unwrap(),1);
}

/// 验证分页无遗漏、输出截断及二进制字段表示。
#[test]
fn row_budget_text_budget_and_pagination_are_lossless_json() {
    let root = tempfile::tempdir().unwrap();
    let mut db = ResearchDb::open(root.path()).unwrap();
    seed(&mut db,250);
    let page = sql(&db,"SELECT id FROM works ORDER BY id",200,0);
    assert_eq!(page["returned"],200);
    assert_eq!(page["nextOffset"],200);
    let next = sql(&db,"SELECT id FROM works ORDER BY id",200,200);
    assert_eq!(next["returned"],50);
    assert!(next["nextOffset"].is_null());
    assert_ne!(page["rows"][199]["id"],next["rows"][0]["id"]);
    db.upsert_fulltext("W0000", &"锂\n\"\\".repeat(30_000)).unwrap();
    let projection = (0..25).map(|n| format!("content AS c{n}")).collect::<Vec<_>>().join(", ");
    let row = sql(&db,&format!("SELECT {projection} FROM works_fulltext"),20,0);
    assert_eq!(row["returned"],1);
    assert_eq!(row["truncated"],true);
    assert!(row["rows"][0]["c0"].as_str().unwrap().contains("<truncated:"));
    assert!(row.to_string().len()<=CATALOG_OUTPUT_BYTES);
    assert_eq!(sql(&db,"SELECT x'0012ff' AS x",20,0)["rows"][0]["x"],"<BLOB 3 bytes>");
    let aliases = (0..64).map(|n| format!("1 AS \"{}{}\"", "\u{0001}".repeat(100), n)).collect::<Vec<_>>().join(",");
    let oversized = format!("SELECT {aliases} FROM works WHERE 0");
    assert!(db.catalog_reader(&CancelToken::new()).unwrap().query(&oversized,20,0).is_err());
}

/// 验证查询超时和取消后调研库仍可正常读写。
#[test]
fn query_time_and_cancel_limits_leave_database_usable() {
    let root = tempfile::tempdir().unwrap();
    let mut db = ResearchDb::open(root.path()).unwrap();
    seed(&mut db,100);
    let heavy = "SELECT count(*) FROM works a,works b,works c,works d,works e";
    let start = Instant::now();
    assert!(db.catalog_reader(&CancelToken::new()).unwrap().query(heavy,10,0).is_err());
    assert!(start.elapsed() < Duration::from_secs(5));
    let cancel = CancelToken::new();
    let signal = cancel.clone();
    let worker = std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(20)); signal.cancel(); });
    assert!(db.catalog_reader(&cancel).unwrap().query(heavy,10,0).is_err());
    worker.join().unwrap();
    assert!(cancel.is_cancelled());
    assert_eq!(sql(&db,"SELECT count(*) AS n FROM works",10,0)["rows"][0]["n"],100);
    db.upsert_works(&[ResearchWork { id:"W-new".into(),title:"After interrupt".into(),..Default::default() }]).unwrap();
    assert_eq!(sql(&db,"SELECT count(*) AS n FROM works",10,0)["rows"][0]["n"],101);
}

/// 验证目录统计及选中文献基于已提交数据和合并记录。
#[test]
fn stats_and_selection_are_actual_committed_research_records() {
    let root = tempfile::tempdir().unwrap();
    let mut db = ResearchDb::open(root.path()).unwrap();
    seed(&mut db,3);
    db.upsert_fulltext("W0000","stored full text").unwrap();
    let direct = rusqlite::Connection::open(root.path().join("research.db")).unwrap();
    direct.execute("INSERT INTO merge_log(old_id,new_id,at) VALUES('old','W0000',0)",[]).unwrap();
    let reader = db.catalog_reader(&CancelToken::new()).unwrap();
    let stats = reader.stats().unwrap();
    assert_eq!(stats["total"],3);
    assert_eq!(stats["withAbstract"],3);
    assert_eq!(stats["withFulltext"],1);
    assert_eq!(stats["oaCount"],2);
    assert_eq!(stats["topSources"][0]["count"],3);
    assert_eq!(stats["topConcepts"][0]["name"],"电池");
    let result = reader.selection(&["old".into(),"W0000".into(),"missing".into()]).unwrap();
    assert_eq!(result.works.len(),1);
    assert_eq!(result.works[0].id,"W0000");
    assert_eq!(result.missing,vec!["missing"]);
    assert_eq!(result.resolved.len(),2);
    assert!(reader.selection(&["*".into()]).is_err());
}

/// 验证空库统计及未提交文献不可见。
#[test]
fn catalog_only_observes_committed_data_and_handles_empty_library() {
    let root = tempfile::tempdir().unwrap();
    let db = ResearchDb::open(root.path()).unwrap();
    let mut writer = rusqlite::Connection::open(root.path().join("research.db")).unwrap();
    let tx = writer.transaction().unwrap();
    tx.execute("INSERT INTO works(id,title,created_at,updated_at) VALUES('pending','Pending',1,1)",[]).unwrap();
    let reader = db.catalog_reader(&CancelToken::new()).unwrap();
    let stats = reader.stats().unwrap();
    assert_eq!(stats["total"],0);
    assert_eq!(stats["abstractPercent"],0.0);
    assert!(reader.selection(&["pending".into()]).unwrap().works.is_empty());
    tx.commit().unwrap();
    assert_eq!(reader.stats().unwrap()["total"],1);
    assert_eq!(reader.selection(&["pending".into()]).unwrap().works[0].title,"Pending");
}
