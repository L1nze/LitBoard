//! 交互式阅读器升级（位图/缩放/批注/摘录/翻译/OCR）与 4 项扩展库治理持久化集成测试。

#![forbid(unsafe_code)]

use cpui::{Context, Key, Offscreen};
use litboard_app::reader_services::{TranslateClient, TranslateRequest};
use litboard_app::{AppState, LitBoardApp};
use litboard_library::WorkspaceService;
use litboard_model::{AttachmentSnapshot, PaperSnapshot};
use litboard_ocr::{OcrEngine, OcrError};
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_reader_core::PageBitmap;
use litboard_types::{AttachmentId, PaperId};
use litboard_ui::{GovAction, ReaderAction, UiAction};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

/// 创建隔离临时库目录。
fn temp_dir(tag: &str) -> PathBuf {
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos());
    std::env::temp_dir().join(format!("litboard-reader-gov-{tag}-{nanos}-{seq}"))
}

/// 构造最小领域文献快照。
fn make_paper(id: &str, key: &str, title: &str, author: &str, year: i64) -> PaperSnapshot {
    let mut p: PaperSnapshot = serde_json::from_str(&format!(r#"{{"id":"{id}"}}"#)).expect("paper");
    p.key = key.to_owned();
    p.key_pinned = true;
    p.title = title.to_owned();
    p.authors = vec![author.to_owned()];
    p.year = Some(year);
    p.tags = vec!["Rust".into()];
    p.doi = format!("10.1000/{key}");
    p.added_at = 1_700_000_000_000;
    p.updated_at = 1_700_000_000_000;
    p
}

/// 离线测试用可注入翻译客户端桩（同时验证免费模式与 API Key 模式）。
struct MockTranslate;

impl TranslateClient for MockTranslate {
    fn translate(&self, req: &TranslateRequest) -> Result<String, String> {
        let mode = if req.api_key.is_empty() { "free" } else { "apikey" };
        Ok(format!("[{mode}:{}] {}", req.target_lang, req.text))
    }
}

/// 离线测试用可注入 OCR 引擎桩（输出唯一可检索关键词）。
struct MockOcr;

impl OcrEngine for MockOcr {
    fn predict_page(&self, bitmap: &PageBitmap) -> Result<String, OcrError> {
        assert!(bitmap.width > 0 && bitmap.height > 0);
        Ok("UniqueOcrQuantumToken verified by litboard-ocr".into())
    }
}

#[test]
fn reader_bitmap_zoom_annotation_excerpt_translate_and_ocr_fulltext() {
    let dir = temp_dir("reader");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let pdf_path = dir.join("sample.pdf");
    let pdf_bytes = build_sample_pdf(
        "Interactive Reader Paper",
        &[
            SamplePageSpec::new(595.0, 842.0, &["Page One: Rust CPUI Architecture", "Fast rendering pipeline."]),
            SamplePageSpec::new(595.0, 842.0, &["Page Two: Evaluation Results", "Zero WebView overhead."]),
        ],
        &[("1. Architecture", 0), ("2. Evaluation", 1)],
    );
    std::fs::write(&pdf_path, &pdf_bytes).expect("write pdf");

    let mut svc = WorkspaceService::open(&dir, &dir).expect("open svc");
    let mut paper = make_paper("p_rd_1", "rd2025", "Interactive Reader Paper", "Chen, Wei", 2025);
    paper.pdf_path = pdf_path.to_string_lossy().into_owned();
    paper.pdf_file_name = "sample.pdf".into();
    paper.attachments.push(AttachmentSnapshot {
        id: AttachmentId::new("att_rd_1").expect("att"), kind: "pdf".into(),
        file_name: "sample.pdf".into(), path: paper.pdf_path.clone(),
        fingerprint: "b".repeat(64), cloud_name: String::new(), sync_signature: String::new(),
        source_library_id: String::new(), zotero_key: None, cloud_hash: None, cloud_size: None, added_at: 1,
    });
    svc.upsert_paper(paper);
    svc.save_incremental().expect("save");
    drop(svc);

    let mut state = AppState::open_library(&dir, &dir).expect("open app");
    state.set_translate_client(Arc::new(MockTranslate));
    state.set_ocr_engine(Arc::new(MockOcr));
    let pid = PaperId::new("p_rd_1").expect("pid");

    state.dispatch(UiAction::OpenPaperReader(pid.clone()));
    let tab_id = state.view.active_tab_id.clone().expect("active tab");
    let (w100, h100) = state.view.reader_tabs[0].page_bitmap.as_ref().expect("bitmap at 100%").size();
    assert!(w100 > 0 && h100 > 0);

    // 缩放 150% 与页码跳转
    state.dispatch(UiAction::Reader(ReaderAction::SetZoom { tab_id: tab_id.clone(), zoom_pct: 150 }));
    let (w150, _) = state.view.reader_tabs[0].page_bitmap.as_ref().expect("bitmap at 150%").size();
    assert!(w150 > w100);
    state.dispatch(UiAction::Reader(ReaderAction::JumpToPage { tab_id: tab_id.clone(), page_1based: 2 }));
    assert_eq!(state.view.reader_tabs[0].page_index, 1);
    assert_eq!(state.view.reader_tabs[0].page_jump_input, "2");

    // 新建高亮批注（写回 SQLite + 本地 PDF）与摘录进笔记
    state.dispatch(UiAction::Reader(ReaderAction::CreateAnnotation {
        tab_id: tab_id.clone(), kind: "highlight".into(), color_hex: 0x34d399,
        text: "Zero WebView overhead.".into(), comment: "核心亮点".into(), write_back_pdf: true,
    }));
    assert_eq!(state.view.reader_tabs[0].annotations.len(), 1);
    state.dispatch(UiAction::Reader(ReaderAction::ExcerptToNote {
        paper_id: pid.clone(), text: "Zero WebView overhead.".into(),
        comment: "摘录测试".into(), create_new_note: false,
    }));
    state.dispatch(UiAction::Reader(ReaderAction::ExcerptToNote {
        paper_id: pid.clone(), text: "Second note excerpt".into(),
        comment: String::new(), create_new_note: true,
    }));

    // 划词翻译（免费与 API Key 双路径）
    state.dispatch(UiAction::Reader(ReaderAction::TranslateSelection {
        tab_id: tab_id.clone(), text: "Fast rendering".into(), target_lang: "zh-CN".into(), api_key: String::new(),
    }));
    assert_eq!(state.view.reader_tabs[0].translate_result, "[free:zh-CN] Fast rendering");
    state.dispatch(UiAction::Reader(ReaderAction::TranslateSelection {
        tab_id: tab_id.clone(), text: "Fast rendering".into(), target_lang: "en".into(), api_key: "sk-test".into(),
    }));
    assert_eq!(state.view.reader_tabs[0].translate_result, "[apikey:en] Fast rendering");

    // OCR 识别并回写 FulltextStore，随后验证全文检索立刻命中
    state.dispatch(UiAction::Reader(ReaderAction::RunOcr { tab_id, full_document: true }));
    assert!(state.view.reader_tabs[0].ocr_status.contains("全文检索"));
    state.dispatch(UiAction::ToggleFulltextSearch);
    state.dispatch(UiAction::SearchChanged("UniqueOcrQuantumToken".into()));
    assert_eq!(state.view.visible_papers.len(), 1);
    assert_eq!(state.view.visible_papers[0].id, pid);
    drop(state);

    // 重启 SQLite 校验批注与摘录笔记 100% 持久化
    let mut reopened = AppState::open_library(&dir, &dir).expect("reopen");
    assert_eq!(reopened.view.visible_papers[0].annotations.len(), 1);
    assert_eq!(reopened.view.visible_papers[0].annotations[0].text, "Zero WebView overhead.");
    reopened.dispatch(UiAction::SelectPaper(Some(pid)));
    assert_eq!(reopened.view.selected_paper_notes.len(), 2);
    assert!(reopened.view.selected_paper_notes.iter().any(|n| n.content.contains("摘录测试")));
    drop(reopened);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn columns_saved_searches_bulk_rename_bibkey_and_clear_all_persist() {
    let dir = temp_dir("extra_gov");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let pdf1 = dir.join("raw_1.pdf");
    let pdf2 = dir.join("raw_2.pdf");
    std::fs::write(&pdf1, b"%PDF-1.4\n%%EOF\n").expect("pdf1");
    std::fs::write(&pdf2, b"%PDF-1.4\n%%EOF\n").expect("pdf2");

    let mut svc = WorkspaceService::open(&dir, &dir).expect("open svc");
    let mut p1 = make_paper("p_e1", "lovelace1843", "Analytical: Engine/Notes?", "Lovelace, Ada", 1843);
    p1.pdf_path = pdf1.to_string_lossy().into_owned();
    p1.pdf_file_name = "raw_1.pdf".into();
    let mut p2 = make_paper("p_e2", "turing1950", "Computing Machinery", "Turing, Alan", 1950);
    p2.pdf_path = pdf2.to_string_lossy().into_owned();
    p2.pdf_file_name = "raw_2.pdf".into();
    svc.upsert_paper(p1);
    svc.upsert_paper(p2);
    svc.save_incremental().expect("save");
    drop(svc);

    let mut state = AppState::open_library(&dir, &dir).expect("open app");

    // 1. 已保存检索持久化
    state.dispatch(UiAction::Governance(GovAction::SaveCurrentSearch {
        name: "古典论文".into(),
        query: "year<=1950".into(),
    }));
    assert_eq!(state.view.gov.saved_searches.len(), 1);
    let saved_id = state.view.gov.saved_searches[0].id.clone();

    // 2. 批量重命名 PDF（磁盘 + SQLite 同步更新，自动消毒冒号/斜杠/问号）
    state.dispatch(UiAction::Governance(GovAction::SelectAllVisible));
    state.dispatch(UiAction::Governance(GovAction::BulkRenamePdfs {
        template: "{author} - {year} - {title}".into(),
    }));
    assert!(!pdf1.exists(), "old raw_1.pdf should be renamed");
    assert!(!pdf2.exists(), "old raw_2.pdf should be renamed");

    // 3. 按 bibkey 检索
    state.dispatch(UiAction::SearchChanged("key:lovelace1843".into()));
    assert_eq!(state.view.visible_papers.len(), 1);
    assert_eq!(state.view.visible_papers[0].citekey, "lovelace1843");
    state.dispatch(UiAction::ClearAllFilters);
    drop(state);

    // 重启校验已保存检索与重命名后的 PDF 路径持久化
    let mut reopened = AppState::open_library(&dir, &dir).expect("reopen");
    assert_eq!(reopened.view.gov.saved_searches.len(), 1);
    assert_eq!(reopened.view.gov.saved_searches[0].name, "古典论文");
    let renamed_p1 = reopened.view.visible_papers.iter().find(|p| p.citekey == "lovelace1843").expect("p1");
    assert!(renamed_p1.attachments[0].file_name.contains("1843"));
    assert!(!renamed_p1.attachments[0].file_name.contains(':'));
    assert!(std::path::Path::new(&renamed_p1.attachments[0].path).is_file());

    // 删除已保存检索并验证持久化
    reopened.dispatch(UiAction::Governance(GovAction::DeleteSavedSearch(saved_id)));
    assert!(reopened.view.gov.saved_searches.is_empty());

    // 清空全部数据并验证重启后为空库
    reopened.dispatch(UiAction::Governance(GovAction::ClearAllData));
    assert_eq!(reopened.view.stats.total_active, 0);
    drop(reopened);

    let after_clear = AppState::open_library(&dir, &dir).expect("reopen after clear");
    assert_eq!(after_clear.view.stats.total_active, 0);
    assert!(after_clear.view.gov.saved_searches.is_empty());
    drop(after_clear);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn extra_columns_and_new_dialogs_render_cleanly_in_offscreen() {
    litboard_ui::install_translations();
    let mut target = Offscreen::new(1280.0, 820.0, 1.0).expect("offscreen");
    let mut ctx = Context::new(litboard_ui::litboard_light_theme());
    let mut app = LitBoardApp::with_synthetic_count(12);
    app.state.view.gov.show_col_tags = true;
    app.state.view.gov.show_col_added = true;
    app.state.view.gov.show_col_updated = true;
    app.state.view.gov.show_col_doi = true;
    ctx.frame(&mut target, &mut app);
    for open in [
        (|a: &mut LitBoardApp| a.state.view.gov.columns_open = true) as fn(&mut LitBoardApp),
        |a| a.state.view.gov.bulk_rename_open = true,
        |a| a.state.view.gov.bibkey_search_open = true,
        |a| a.state.view.gov.clear_all_open = true,
    ] {
        open(&mut app);
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
        assert!(app.state.view.gov.any_dialog_open());
        ctx.input.push_key(Key::Escape);
        ctx.frame(&mut target, &mut app);
        ctx.frame(&mut target, &mut app);
        assert!(!app.state.view.gov.any_dialog_open());
    }
    let pid = app.state.view.visible_papers[0].id.clone();
    app.state.dispatch(UiAction::OpenPaperReader(pid));
    ctx.frame(&mut target, &mut app);
    ctx.frame(&mut target, &mut app);
}
