//! 隔离检查 CSV 字段、重命名模板与批量 PDF 导出。

use litboard_app::AppState;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_ui::{GovAction, UiAction};

/// 生成有明确作者与出版信息的本地主件。
fn sample() -> (tempfile::TempDir, AppState) {
    let dir = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    let file = dir.path().join("original.pdf");
    let lines = ["Title: Sample", "Authors: Alice Brown; Bob Green; Grace Lin; Frank Xu",
        "Year: 2025", "Journal: Lit Journal", "Abstract: An export sample."];
    let page = SamplePageSpec::new(595.0, 842.0, &lines);
    std::fs::write(&file, build_sample_pdf("Sample", &[page], &[])).unwrap();
    app.import_local_files(&[file]);
    app.dispatch(UiAction::Governance(GovAction::SelectAllVisible));
    (dir, app)
}

/// 模板使用姓氏并展开全部六种占位符。
#[test]
fn rename_uses_all_legacy_tokens() {
    let (_dir, mut app) = sample();
    let key = app.view.visible_papers[0].citekey.clone();
    app.dispatch(UiAction::Governance(GovAction::BulkRenamePdfs {
        template: "{author}-{authors3}-{year}-{title}-{venue}-{citekey}".into(),
    }));
    let name = &app.view.visible_papers[0].attachments[0].file_name;
    assert_eq!(name, &format!("Brown-Brown, Green, Lin et al.-2025-Sample-Lit Journal-{key}.pdf"));
}

/// 单元格首字符不可触发公式，摘要和被引随条目导出。
#[test]
fn csv_preserves_legacy_columns_and_escapes_formulas() {
    let (_dir, mut app) = sample();
    app.dispatch(UiAction::SubmitPasteBibtex("@article{x,title={=1+2}}".into()));
    let fx = app.dispatch(UiAction::ExecuteExport(litboard_ui::ExportFormat::Csv));
    let Some(litboard_platform::ClipboardAction::CopyText(csv)) = fx.clipboard else { panic!("csv") };
    assert!(csv.contains("An export sample."));
    assert!(csv.contains("CitationSource") && csv.contains("Citations"));
    assert!(csv.contains("'=1+2"));
}

/// 目录确认前冻结选择，重名不覆盖，取消不写入。
#[test]
fn export_selected_pdf_preserves_existing_files_and_selection() {
    use litboard_ui::IntegrationAction::{ExportPdfsTo, RequestPdfExport};
    let (dir, mut app) = sample();
    let destination = dir.path().join("out");
    std::fs::create_dir(&destination).unwrap();
    let existing = destination.join("Brown - 2025 - Sample.pdf");
    std::fs::write(&existing, b"preserve").unwrap();
    assert!(app.dispatch(UiAction::Integration(RequestPdfExport)).open_pdf_export_dialog);
    app.dispatch(UiAction::Integration(ExportPdfsTo(None)));
    assert_eq!(std::fs::read_dir(&destination).unwrap().count(), 1);
    assert!(app.dispatch(UiAction::Integration(RequestPdfExport)).open_pdf_export_dialog);
    app.dispatch(UiAction::Governance(GovAction::ClearChecked));
    app.dispatch(UiAction::Integration(ExportPdfsTo(Some(destination.clone()))));
    let fx = app.wait_for_background_jobs(std::time::Duration::from_secs(5));
    assert!(fx.toast.unwrap().contains("已导出 1 个 PDF"));
    assert_eq!(std::fs::read(existing).unwrap(), b"preserve");
    assert_eq!(std::fs::read(destination.join("Brown - 2025 - Sample (2).pdf")).unwrap(),
        std::fs::read(dir.path().join("original.pdf")).unwrap());
    assert!(!app.dispatch(UiAction::Integration(RequestPdfExport)).open_pdf_export_dialog);
}

/// 选择自定义上标样式后，Word 导出也应使用该样式。
#[test]
fn word_export_obeys_the_selected_csl_style() {
    use litboard_ui::IntegrationAction::{SetCustomCslPath, ExportWordDocxTo};
    use std::io::Read;
    let (dir, mut app) = sample();
    let csl = dir.path().join("nature.csl");
    std::fs::write(&csl, include_str!("../../litboard-citation/tests/fixtures/csl/nature.csl")).unwrap();
    app.dispatch(UiAction::Integration(SetCustomCslPath(csl.to_string_lossy().into_owned())));
    let target = dir.path().join("paper.docx");
    app.dispatch(UiAction::Integration(ExportWordDocxTo(target.to_string_lossy().into_owned())));
    let mut zip = zip::ZipArchive::new(std::fs::File::open(target).unwrap()).unwrap();
    let mut xml = String::new();
    zip.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
    assert!(xml.contains("ADDIN LitBoard.Citation.1"));
    assert!(xml.contains("ADDIN LitBoard.Bibliography.1"));
    assert!(xml.contains(r#"<w:vertAlign w:val="superscript"/>"#));
    assert!(!xml.contains("&lt;sup&gt;"));
    assert!(!xml.contains("&lt;div class="));
}
