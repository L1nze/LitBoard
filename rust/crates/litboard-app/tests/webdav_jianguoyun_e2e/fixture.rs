//! 构建带 PDF 和网页快照的本机同步样本。
use super::*;

/// 为设备 A 写入含真实二进制 PDF 与目录快照的 2 篇文献。
pub(super) fn seed_device_a_library(cfg: &Path, lib: &Path) -> (Vec<u8>, Vec<u8>) {
    let (pdf_path, snap_dir) = (cfg.join("src_a.pdf"), cfg.join("src_snap"));
    fs::create_dir_all(&snap_dir).expect("snap");
    let pdf: Vec<u8> = (0..32_000u32).map(|i| ((i * 17 + 3) & 0xff) as u8).collect();
    let html = b"<!doctype html><title>Saved</title><p>Hello Jianguoyun</p>".to_vec();
    fs::write(&pdf_path, &pdf).unwrap();
    fs::write(snap_dir.join("index.html"), &html).unwrap();
    let mut p1: PaperSnapshot = serde_json::from_value(serde_json::json!({"id": "p1", "title": "Alpha Paper", "updatedAt": 100})).unwrap();
    p1.attachments.push(make_att("att_pdf", "pdf", "alpha.pdf", &pdf_path));
    let mut p2: PaperSnapshot = serde_json::from_value(serde_json::json!({"id": "p2", "title": "Beta Snapshot", "updatedAt": 100})).unwrap();
    p2.attachments.push(make_att("att_snap", "snapshot", "index.html", &snap_dir));
    let ws = WorkspaceSnapshot { papers: vec![p1, p2], notes: vec![], folders: vec![], saved_searches: vec![], tag_colors: BTreeMap::new(), tag_color_records: vec![] };
    WorkspaceService::open(cfg, lib).expect("svc").replace_all(ws).expect("seed");
    (pdf, html)
}
