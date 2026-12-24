//! 单件自动索引的真实隔离 SQLite 与本地文件回归。
use super::*;
use litboard_library::WorkspaceService;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_reader_epub::{SampleEpubChapter, build_sample_epub};
use litboard_search::FulltextStore;
use serde_json::json;
use std::path::PathBuf;

struct Fixture {
    dir: tempfile::TempDir,
    att: AttachmentSnapshot,
    store: SharedFulltextStore,
}

impl Fixture {
    /// 创建指定路径、类型及指纹状态的索引测试附件。
    fn new(relative: &str, kind: &str, bytes: &[u8], recorded_hash: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        let fingerprint = if recorded_hash { sha256_hex(bytes) } else { String::new() };
        Self::from_path(dir, path, kind, &fingerprint)
    }

    /// 将指定附件登记到隔离库并打开全文索引。
    fn from_path(dir: tempfile::TempDir, path: PathBuf, kind: &str, fingerprint: &str) -> Self {
        let mut service = WorkspaceService::open(dir.path(), dir.path()).unwrap();
        let data = json!({"papers":[{"id":"p1","title":"Auto index","attachments":[{
            "id":"att1","kind":kind,"fileName":path.file_name().unwrap().to_string_lossy(),"path":path,"fingerprint":fingerprint,"addedAt":10
        }]}]});
        service.replace_all(serde_json::from_value(data).unwrap()).unwrap();
        let att = service.workspace().papers[0].attachments[0].clone();
        let store = SharedFulltextStore::new(FulltextStore::open_library(dir.path()).unwrap());
        Self { dir, att, store }
    }

    /// 执行受管附件自动全文索引并返回写入状态。
    fn index(&self) -> bool {
        let root = self.dir.path();
        index_saved_attachment(&self.store, "p1", &self.att, root, root, &CancelToken::new()).unwrap()
    }

    /// 读取指定附件已有的全文记录。
    fn entry(&self, attachment: &str) -> Option<litboard_search::FulltextRecord> {
        self.store.with_store(|s| s.get("p1", attachment, false)).unwrap()
    }

    /// 构造固定更新时间的既有全文索引条目。
    fn frozen_entry(&self, method: &str, content: &str) -> FulltextEntry {
        FulltextEntry { paper_id: "p1".into(), attachment_id: self.att.id.as_str().into(), fingerprint: self.att.fingerprint.clone(), method: method.into(), pages: vec![content.into()], updated_at: 100 }
    }

}

/// 生成包含指定正文的合成PDF。
fn pdf(text: &str) -> Vec<u8> { build_sample_pdf("Test", &[SamplePageSpec::new(595.0, 842.0, &[text])], &[]) }

/// 验证有无指纹记录的PDF均只建立一次真实正文索引。
#[test]
fn saved_pdf_fills_actual_body_only_once_and_keeps_old_fingerprintless_records() {
    for recorded in [true, false] {
        let bytes = pdf("AutoIndexNeedle");
        let fx = Fixture::new("synced-attachments/items/p1/test.pdf", "pdf", &bytes, recorded);
        assert!(fx.index());
        let entry = fx.entry("att1").unwrap();
        assert_eq!(entry.fingerprint, sha256_hex(&bytes));
        assert!(entry.pages.join(" ").contains("AutoIndexNeedle"));
        assert!(!fx.index());
        assert_eq!(fx.entry("att1").unwrap(), entry);
    }
}

/// 验证受管EPUB提取真实章节正文。
#[test]
fn managed_epub_extracts_real_chapter_text() {
    let bytes = build_sample_epub("Book", &[SampleEpubChapter::new("ch", "Chapter", "<p>AutoEpubNeedle</p>", "")]);
    let fx = Fixture::new("attachments/book.epub", "epub", &bytes, true);
    assert!(fx.index());
    let entry = fx.entry("att1").unwrap();
    assert_eq!(entry.method, "epub");
    assert!(entry.pages.join(" ").contains("AutoEpubNeedle"));
}

/// 验证已有全文和旧版主附件识别索引得到保留。
#[test]
fn old_content_and_primary_legacy_ocr_are_preserved() {
    for (id, method) in [("att1", "extract"), ("att1", "ocr"), ("", "ocr"), ("", "extract")] {
        let fx = Fixture::new("pdfs/test.pdf", "pdf", &pdf("New Body"), true);
        let mut entry = fx.frozen_entry(method, "Old retained content");
        entry.attachment_id = id.into();
        fx.store.with_store(|s| s.put(&entry)).unwrap();
        assert!(!fx.index());
        assert_eq!(fx.entry(id).unwrap().pages, ["Old retained content"]);
        if id.is_empty() { assert!(fx.entry("att1").is_none()); }
    }
}

/// 验证内容变化、缺失、未受管及扫描附件不建立索引。
#[test]
fn changed_missing_unmanaged_or_scanned_files_do_not_produce_entries() {
    let changed = Fixture::new("bridge_pdfs/test.pdf", "pdf", &pdf("Original"), true);
    std::fs::write(&changed.att.path, pdf("Different")).unwrap();
    assert!(!changed.index());
    let missing = Fixture::new("attachments/missing.pdf", "pdf", &pdf("Missing"), true);
    std::fs::remove_file(&missing.att.path).unwrap();
    assert!(!missing.index());
    let external = Fixture::new("unknown/external.pdf", "pdf", &pdf("Unmanaged"), true);
    assert!(!external.index());
    let blank = Fixture::new("pdfs/blank.pdf", "pdf", &pdf(""), true);
    assert!(!blank.index());
    for fx in [&changed, &missing, &external, &blank] { assert!(fx.entry("att1").is_none()); }
}

/// 验证旧附件无指纹时仍拒绝二次校验中变化的内容。
#[test]
fn revalidation_rejects_changed_bytes_even_when_old_record_had_no_hash() {
    let fx = Fixture::new("pdfs/test.pdf", "pdf", &pdf("Original"), false);
    let path = Path::new(&fx.att.path);
    let root = managed_root(path, fx.dir.path(), fx.dir.path()).unwrap();
    let file = open_managed(path, &root).unwrap();
    let metadata = file.metadata().unwrap();
    let original = sha256_hex(&std::fs::read(path).unwrap());
    drop(file);
    std::fs::write(path, pdf("Changed!")).unwrap();
    assert!(verify_current_file(path, &root, &metadata, &original, &CancelToken::new()).unwrap().is_none());
    assert!(fx.entry("att1").is_none());
}

/// 验证任务取消或切换文献库后不会写入索引。
#[test]
fn cancelled_and_switched_library_tasks_do_not_write_indexes() {
    let fx = Fixture::new("pdfs/test.pdf", "pdf", &pdf("Cancelled"), true);
    let other = Fixture::new("pdfs/test.pdf", "pdf", &pdf("Other"), true);
    let cancel = CancelToken::new();
    cancel.cancel();
    assert!(!index_saved_attachment(&fx.store, "p1", &fx.att, fx.dir.path(), fx.dir.path(), &cancel).unwrap());
    assert!(!index_saved_attachment(&other.store, "p1", &fx.att, fx.dir.path(), fx.dir.path(), &CancelToken::new()).unwrap());
    assert!(fx.entry("att1").is_none());
    assert!(other.entry("att1").is_none());
}

/// 验证拒绝通过受管目录链接读取外部文件。
#[test]
fn managed_directory_link_to_external_file_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    let bytes = pdf("Must not read");
    std::fs::write(outside.join("file.pdf"), &bytes).unwrap();
    let managed = dir.path().join("pdfs");
    std::fs::create_dir(&managed).unwrap();
    let link = managed.join("linked");
    #[cfg(windows)] {
        let output = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(&outside).output().unwrap();
        assert!(output.status.success(), "junction creation failed");
    }
    #[cfg(unix)] std::os::unix::fs::symlink(&outside, &link).unwrap();
    let fx = Fixture::from_path(dir, link.join("file.pdf"), "pdf", &sha256_hex(&bytes));
    assert!(!fx.index());
    assert!(fx.entry("att1").is_none());
    #[cfg(windows)] std::fs::remove_dir(&link).unwrap();
    #[cfg(unix)] std::fs::remove_file(&link).unwrap();
}

/// 验证旧版主附件索引保留且补充附件仍能独立索引。
#[test]
fn legacy_primary_index_does_not_hide_a_supplement() {
    let fx = Fixture::new("pdfs/main.pdf", "pdf", &pdf("Main"), true);
    let bytes = pdf("SupplementNeedle");
    let second = fx.dir.path().join("pdfs/supplement.pdf");
    std::fs::write(&second, &bytes).unwrap();
    let mut service = WorkspaceService::open(fx.dir.path(), fx.dir.path()).unwrap();
    let mut paper = service.workspace().papers[0].clone();
    let attachment: AttachmentSnapshot = serde_json::from_value(json!({"id":"att2","kind":"pdf","path":second,"fingerprint":sha256_hex(&bytes),"addedAt":20})).unwrap();
    paper.attachments.push(attachment.clone());
    service.upsert_paper(paper);
    service.save_incremental().unwrap().into_result().unwrap();
    let mut legacy = fx.frozen_entry("ocr", "Legacy main OCR");
    legacy.attachment_id.clear();
    fx.store.with_store(|s| s.put(&legacy)).unwrap();
    assert!(index_saved_attachment(&fx.store, "p1", &attachment, fx.dir.path(), fx.dir.path(), &CancelToken::new()).unwrap());
    assert!(fx.entry("att2").unwrap().pages.join(" ").contains("SupplementNeedle"));
    assert_eq!(fx.entry("").unwrap().pages, ["Legacy main OCR"]);
}

/// 自动补建涵盖历史受管文件，外部缓存即便嵌套也需避开。
#[test]
fn includes_legacy_owned_pdfs_without_traversing_external_cache() {
    let bytes=pdf("Recovered paper");
    for folder in ["open-access-pdf","zotero-migrated-attachments","restored-assets"] {
        let fixture=Fixture::new(&format!("{folder}/paper.pdf"),"pdf",&bytes,true);
        assert!(fixture.index(),"{folder}");
        assert!(fixture.entry("att1").unwrap().pages[0].contains("Recovered paper"));
    }
    for name in [".ai_cache",".AI-CACHE"] {
        let fixture=Fixture::new(&format!("attachments/{name}/paper.pdf"),"pdf",&bytes,true);
        assert!(!fixture.index(),"{name}");
    }
}
