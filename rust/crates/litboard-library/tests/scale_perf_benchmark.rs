//! 维度 5：10,000 篇与 50,000 篇大库持久化及单篇增量保存性能压测（实测打开与增量保存毫秒数）。

#![forbid(unsafe_code)]

use litboard_library::WorkspaceService;
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_types::PaperId;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

static SEQ: AtomicU64 = AtomicU64::new(1);

/// 创建隔离临时压测目录。
fn iso_root(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("litboard-lib-bench-{tag}-{nanos}-{seq}"));
    let cfg = root.join("cfg");
    let lib = root.join("lib");
    fs::create_dir_all(&cfg).expect("cfg");
    fs::create_dir_all(&lib).expect("lib");
    (root, cfg, lib)
}

/// 批量构造 `count` 篇确定性测试文献（无额外 JSON 反序列化开销）。
fn build_bulk_papers(count: usize) -> Vec<PaperSnapshot> {
    let mut papers = Vec::with_capacity(count);
    for i in 0..count {
        let mut p: PaperSnapshot = serde_json::from_value(serde_json::json!({
            "id": format!("p_{i:05}"),
            "key": format!("k{i:05}"),
            "title": format!("Benchmark Paper {i:05}"),
            "year": 2018 + (i % 9) as i64,
            "tags": [if i == count - 7 { "TargetBench" } else { "Bulk" }],
            "status": "unread",
            "addedAt": 1700000000000_i64 + i as i64,
            "updatedAt": 1700000000000_i64 + i as i64
        }))
        .expect("paper");
        p.id = PaperId::new(format!("p_{i:05}")).expect("id");
        papers.push(p);
    }
    papers
}

/// 运行指定规模 `count` 的全量写入、冷打开、单篇增量保存与重启无损验证。
fn run_scale_benchmark(count: usize) {
    let (root, cfg, lib) = iso_root(&format!("n{count}"));
    let papers = build_bulk_papers(count);
    let mut svc = WorkspaceService::open(&cfg, &lib).expect("open empty");

    let t_full = Instant::now();
    svc.replace_all(WorkspaceSnapshot {
        papers, notes: vec![], folders: vec![], saved_searches: vec![],
        tag_colors: BTreeMap::new(), tag_color_records: vec![],
    })
    .expect("seed bulk");
    let full_ms = t_full.elapsed().as_millis();
    drop(svc);

    let t_open = Instant::now();
    let mut svc = WorkspaceService::open(&cfg, &lib).expect("reopen bulk");
    let open_ms = t_open.elapsed().as_millis();
    assert_eq!(svc.workspace().papers.len(), count);

    let target_idx = count - 7;
    let mut edited = svc.workspace().papers[target_idx].clone();
    edited.title = format!("Edited Bench Target {target_idx}");
    svc.upsert_paper(edited);

    let t_inc = Instant::now();
    let rcpt = svc.save_incremental().expect("incremental save");
    let inc_ms = t_inc.elapsed().as_millis();
    assert_eq!(rcpt.papers_written, 1);
    assert!(rcpt.conflicts.is_empty());
    drop(svc);

    // 关闭重开校验修改已落盘且总篇数零丢失
    let verify = WorkspaceService::open(&cfg, &lib).expect("verify reopen");
    assert_eq!(verify.workspace().papers.len(), count);
    let target = verify.search("tag:TargetBench");
    assert_eq!(target.len(), 1);
    assert_eq!(target[0].title, format!("Edited Bench Target {target_idx}"));
    drop(verify);

    eprintln!("[BENCH] papers={count} full_rewrite_ms={full_ms} open_ms={open_ms} incremental_save_ms={inc_ms}");
    assert!(
        inc_ms * 5 < full_ms.max(50),
        "单篇增量保存 ({inc_ms}ms) 必须显著快于全量重写 ({full_ms}ms)"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn benchmark_10k_and_50k_open_and_single_paper_incremental_save() {
    run_scale_benchmark(10_000);
    run_scale_benchmark(50_000);
}
