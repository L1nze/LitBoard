//! 新导入 PDF 自动归并的隔离文献服务测试。

use litboard_library::{PaperChanges, WorkspaceService};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot, normalize_paper};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

struct Fixture {
    root: PathBuf,
    source: PaperSnapshot,
}

impl Fixture {
    /// 创建新旧PDF文件及自动归并所需临时库。
    fn new() -> Self {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("lb-fresh-pdf-{stamp}-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let source = paper(&root, "p_imp_123_1", "", "new.pdf", b"new synthetic PDF", "new-folder");
        let target = paper(&root, "target", "10.1234/original", "old.pdf", b"old PDF", "old-folder");
        let fixture = Self { root, source: serde_json::from_value(source).unwrap() };
        fixture.seed(target);
        fixture
    }

    /// 打开夹具专用配置目录与文献库。
    fn open(&self) -> WorkspaceService {
        WorkspaceService::open(&self.root.join("cfg"), &self.root.join("lib")).unwrap()
    }

    /// 初始化目标文献、批注、笔记、目录及无关题录。
    fn seed(&self, mut target: Value) {
        target["authors"] = json!(["Manual, Jane"]);
        target["pdfAnnotations"] = json!([{
            "id":"old-ann", "type":"highlight", "color":"#ffff00", "attachmentId":"att_target",
            "position":{"pageIndex":0,"rects":[]}, "createdAt":1,"updatedAt":1,"text":"old annotation"
        }]);
        let ws: WorkspaceSnapshot = serde_json::from_value(json!({
            "papers": [target, {"id":"other", "title":"Unrelated", "addedAt":1,"updatedAt":1}],
            "folders": [{"id":"old-folder","name":"Old", "updatedAt":1}, {"id":"new-folder","name":"New", "updatedAt":1}],
            "notes": [{"id":"old-note","paperId":"target","content":"Keep note","createdAt":1,"updatedAt":1}]
        })).unwrap();
        self.open().replace_all(ws).unwrap();
    }

    /// 保存新导入来源题录并返回其当前快照。
    fn import(&self, svc: &mut WorkspaceService) -> PaperSnapshot {
        svc.upsert_paper(self.source.clone());
        save(svc);
        find(svc, self.source.id.as_str())
    }
}

impl Drop for Fixture {
    /// 释放归并测试夹具时删除隔离目录。
    fn drop(&mut self) { fs::remove_dir_all(&self.root).unwrap(); }
}

/// 创建合成PDF文件并生成带真实指纹的题录。
fn paper(root: &Path, id: &str, doi: &str, name: &str, bytes: &[u8], folder: &str) -> Value {
    let path = root.join(name);
    fs::write(&path, bytes).unwrap();
    let fp = litboard_assets::sha256_file(&path).unwrap().0;
    json!({"id":id,"title":"Shared article","doi":doi,"addedAt":1,"updatedAt":1,
        "folderIds":[folder],"attachments":[{"id":format!("att_{id}"),"kind":"pdf","fileName":name,
        "path":path,"fingerprint":fp,"addedAt":1}]})
}

/// 增量保存服务中的未提交更改并确认成功。
fn save(svc: &mut WorkspaceService) {
    svc.save_incremental().unwrap().into_result().unwrap();
}

/// 按标识取得当前题录快照副本。
fn find(svc: &WorkspaceService, id: &str) -> PaperSnapshot {
    svc.workspace().papers.iter().find(|p| p.id.as_str() == id).unwrap().clone()
}

/// 生成追加来源附件并补齐出版信息的归并候选。
fn proposed(svc: &WorkspaceService, source: &PaperSnapshot) -> PaperSnapshot {
    let mut target = find(svc, "target");
    litboard_core::merge_import_into_base(&mut target, source);
    target.abstract_text = "Recovered abstract".into();
    target.year = Some(2025);
    target.volume = "12".into();
    target.issue = "3".into();
    target.pages = "61-69".into();
    target.issn = "1234-5678".into();
    target.updated_at = 2;
    normalize_paper(&mut target);
    target
}

/// 断言归并未执行，来源及目标原附件均保留。
fn assert_both(svc: &WorkspaceService, source: &PaperSnapshot) {
    assert_eq!(svc.workspace().papers.len(), 3);
    assert_eq!(find(svc, source.id.as_str()), *source);
    assert_eq!(find(svc, "target").attachments.len(), 1);
}

/// 验证归并保留目标文件、笔记及无关历史，重启一致。
#[test]
fn merge_preserves_target_files_notes_and_unrelated_history_after_restart() {
    let fixture = Fixture::new();
    let mut svc = fixture.open();
    let mut target = find(&svc, "target");
    target.title = "User title".into();
    svc.upsert_paper(target);
    save(&mut svc);
    set_rating(&mut svc, 2);
    assert!(matches!(svc.take_paper_changes(), PaperChanges::Initial));
    let source = fixture.import(&mut svc);
    set_rating(&mut svc, 3);
    assert!(svc.undo());
    save(&mut svc);
    let merged = proposed(&svc, &source);
    svc.merge_fresh_pdf(&source, merged.clone()).unwrap();
    let PaperChanges::Saved(ids) = svc.take_paper_changes() else { panic!("incremental changes") };
    assert_eq!(ids, [("other".into(), false), ("target".into(), false)].into());
    assert!(!svc.has_unsaved_changes());
    assert_eq!(svc.history_flags(), (true, true));
    check_history(&mut svc);
    assert_merged(&svc, &source, &merged);
    drop(svc);
    assert_merged(&fixture.open(), &source, &merged);
}

/// 更新无关文献的评分并保存。
fn set_rating(svc: &mut WorkspaceService, rating: i64) {
    let mut other = find(svc, "other");
    other.rating = rating;
    svc.upsert_paper(other);
    save(svc);
}

/// 验证无关评分历史仍可按顺序撤销及重做。
fn check_history(svc: &mut WorkspaceService) {
    assert!(svc.redo());
    save(svc);
    assert_eq!(find(svc, "other").rating, 3);
    assert!(svc.undo());
    save(svc);
    assert_eq!(find(svc, "other").rating, 2);
    assert!(svc.undo());
    save(svc);
    assert_eq!(find(svc, "other").rating, 0);
    assert!(!svc.undo());
}

/// 断言归并题录、原始文件、笔记与基线签名正确。
fn assert_merged(svc: &WorkspaceService, source: &PaperSnapshot, merged: &PaperSnapshot) {
    assert_eq!(svc.workspace().papers.len(), 2);
    let target = find(svc, "target");
    assert_eq!(&target, merged);
    assert_eq!(target.folder_ids, ["old-folder", "new-folder"]);
    assert_eq!(target.authors, ["Manual, Jane"]);
    assert_eq!(target.notes, "Keep note");
    assert_eq!(target.pdf_annotations[0].attachment_id, "att_target");
    assert_eq!(target.attachments[1], source.attachments[0]);
    assert_eq!(target.pdf_path, target.attachments[0].path);
    assert_eq!(fs::read(&target.attachments[0].path).unwrap(), b"old PDF");
    assert_eq!(fs::read(&target.attachments[1].path).unwrap(), b"new synthetic PDF");
    assert_eq!(svc.workspace().notes[0].paper_id, "target");
    assert!(!svc.base_signatures().papers.contains_key(source.id.as_str()));
}

/// 验证分组编辑即使撤销也不会恢复来源归并资格。
#[test]
fn grouped_edit_does_not_leave_edited_source_eligible_after_undo() {
    let fixture = Fixture::new();
    let mut svc = fixture.open();
    let source = fixture.import(&mut svc);
    svc.begin_history_group();
    let mut edit = source.clone();
    edit.tags.push("user tag".into());
    svc.upsert_paper(edit);
    set_rating(&mut svc, 2);
    svc.finish_history_group("bulk");
    save(&mut svc);
    assert!(!svc.is_fresh_pdf_source(&find(&svc, source.id.as_str())));
    assert!(svc.undo());
    save(&mut svc);
    assert_eq!(find(&svc, source.id.as_str()), source);
    assert_eq!(find(&svc, "other").rating, 0);
    assert!(!svc.is_fresh_pdf_source(&source));
}

/// 验证自动归并后无关分组编辑仍可一次撤销。
#[test]
fn automatic_merge_retains_unrelated_group_as_one_undo() {
    let fixture = Fixture::new();
    let mut svc = fixture.open();
    let source = fixture.import(&mut svc);
    svc.begin_history_group();
    set_rating(&mut svc, 2);
    set_rating(&mut svc, 3);
    svc.finish_history_group("bulk");
    assert!(svc.is_fresh_pdf_source(&source));
    let merged = proposed(&svc, &source);
    svc.merge_fresh_pdf(&source, merged.clone()).unwrap();
    assert!(svc.undo());
    save(&mut svc);
    assert_eq!(find(&svc, "other").rating, 0);
    assert!(!svc.undo());
    assert_merged(&fixture.open(), &source, &merged);
}

/// 验证编辑后撤销或跨会话的来源均无法自动归并。
#[test]
fn stale_session_and_edited_then_undone_source_are_rejected() {
    let fixture = Fixture::new();
    let mut svc = fixture.open();
    let source = fixture.import(&mut svc);
    let mut edited = source.clone();
    edited.title = "Manually edited".into();
    svc.upsert_paper(edited);
    save(&mut svc);
    assert!(svc.undo());
    save(&mut svc);
    set_rating(&mut svc, 2); // 清空重做栈，仍不能把已编辑的来源当作新条目。
    let merged = proposed(&svc, &source);
    assert!(svc.merge_fresh_pdf(&source, merged.clone()).is_err());
    assert_both(&svc, &source);
    drop(svc);
    let mut reopened = fixture.open();
    assert!(reopened.merge_fresh_pdf(&source, merged).is_err());
    assert_both(&reopened, &source);
}

/// 验证未保存更改及丢失目标信息的归并方案被拒绝。
#[test]
fn rejects_dirty_state_and_target_metadata_or_attachment_loss() {
    let fixture = Fixture::new();
    let mut svc = fixture.open();
    let source = fixture.import(&mut svc);
    let merged = proposed(&svc, &source);
    let mut changed = find(&svc, "other");
    changed.rating = 1;
    svc.upsert_paper(changed);
    assert!(svc.merge_fresh_pdf(&source, merged.clone()).is_err());
    assert!(svc.has_unsaved_changes());
    save(&mut svc);
    for invalid in [
        PaperSnapshot { title: "Override".into(), ..merged.clone() },
        PaperSnapshot { authors: vec!["Other".into()], creators: vec![], ..merged.clone() },
        PaperSnapshot { attachments: vec![source.attachments[0].clone()], ..merged.clone() },
        PaperSnapshot { folder_ids: vec!["old-folder".into()], ..merged.clone() },
        PaperSnapshot { pdf_annotations: vec![], ..merged.clone() },
        PaperSnapshot { notes: String::new(), ..merged.clone() },
    ] {
        assert!(svc.merge_fresh_pdf(&source, invalid).is_err());
        assert_both(&svc, &source);
    }
    assert_both(&fixture.open(), &source);
}

/// 验证来源已有阅读位置或目标被外部编辑时拒绝归并。
#[test]
fn external_target_edit_and_source_read_position_block_merge() {
    let fixture = Fixture::new();
    let mut svc = fixture.open();
    let source = fixture.import(&mut svc);
    let merged = proposed(&svc, &source);
    let key = format!("readpos:{}:{}", source.id.as_str(), source.attachments[0].id.as_str());
    svc.set_read_position(&key, &json!(2)).unwrap();
    assert!(svc.merge_fresh_pdf(&source, merged.clone()).is_err());
    assert_both(&svc, &source);
    let mut other = fixture.open();
    let mut target = find(&other, "target");
    target.title = "External edit".into();
    other.upsert_paper(target);
    save(&mut other);
    assert!(matches!(svc.merge_fresh_pdf(&source, merged), Err(litboard_db::DbError::Conflict(_))));
    let reopened = fixture.open();
    assert_both(&reopened, &source);
    assert_eq!(find(&reopened, "target").title, "External edit");
}

#[path = "fresh_pdf_merge/identity.rs"]
mod identity;
