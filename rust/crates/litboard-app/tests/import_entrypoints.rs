//! 通过应用入口验证导入目录、混合批次及真实保存反馈。
#![forbid(unsafe_code)]

use litboard_app::AppState;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_ui::UiAction;
use std::fs;

/// 生成与旧版文件选择一致的四种编码。
fn encoded(text: &str, encoding: u8) -> Vec<u8> {
    match encoding {
        0 => text.as_bytes().to_vec(),
        1 => [b"\xef\xbb\xbf".as_slice(), text.as_bytes()].concat(),
        2 => std::iter::once(0xfeff).chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect(),
        3 => std::iter::once(0xfeff).chain(text.encode_utf16()).flat_map(u16::to_be_bytes).collect(),
        _ => unreachable!(),
    }
}

/// 四种编码均保留题名和紧凑日期。
#[test]
fn encoded_reference_files() {
    let cases = [("ris", "TY  - JOUR\nTI  - 合成文献\nDA  - 20240229\nER  -"),
        ("json", r#"[{"type":"article-journal","title":"合成文献"}]"#),
        ("bib", "@article{sample,title={合成文献}}"),
        ("txt", "@article{sample,title={合成文献}}")];
    for (ext, text) in cases {
        for code in 0..4 {
            let dir = tempfile::tempdir().unwrap();
            let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
            let path = dir.path().join(format!("sample.{ext}"));
            fs::write(&path, encoded(text, code)).unwrap();
            let msg = app.import_local_files(&[path]);
            assert!(msg.contains("新增 1"), "{ext} encoding {code}: {msg}");
            let paper = &app.view.visible_papers[0];
            assert_eq!(paper.title, "合成文献");
            if ext == "ris" { assert_eq!(paper.year, Some(2024)); }
        }
    }
}

/// 编码备份混选和损坏JSON都不产生写入。
#[test]
fn encoded_backup_preserves_mixed_batch_guard() {
    for code in 0..4 {
        let dir = tempfile::tempdir().unwrap();
        let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
        let backup = dir.path().join("backup.json");
        let bib = dir.path().join("ordinary.bib");
        fs::write(&backup, encoded(r#"{"papers":[{"id":"sample","title":"合成备份"}]}"#, code)).unwrap();
        fs::write(&bib, BIB).unwrap();
        for paths in [[backup.clone(), bib.clone()], [bib.clone(), backup.clone()]] {
            assert!(app.import_local_files(&paths).contains("单独"));
            assert!(app.view.visible_papers.is_empty());
            assert!(app.view.restore_json_prompt.is_none());
        }
        app.import_local_files(&[backup]);
        assert!(app.view.restore_json_prompt.is_some());
        app.dispatch(UiAction::ConfirmJsonRestore);
        assert_eq!(app.view.visible_papers[0].title, "合成备份");
        let broken = dir.path().join("broken.json");
        fs::write(&broken, [0xff, 0xfe, 0x41]).unwrap();
        let message = app.import_local_files(&[bib, broken]);
        assert!(message.contains("失败") && message.contains("UTF-16") && !message.contains("BibTeX"), "{message}");
        assert_eq!(app.view.visible_papers.len(), 1);
    }
}

/// 损坏RIS与未支持XML有准确的迁移反馈。
#[test]
fn invalid_ris_and_xml_report_correct_format() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    let ris = dir.path().join("broken.ris");
    fs::write(&ris, [0xff, 0xfe, 0x41]).unwrap();
    let message = app.import_local_files(&[ris]);
    assert!(message.contains("broken.ris") && message.contains("UTF-16") && !message.contains("BibTeX"), "{message}");
    let xml = dir.path().join("endnote.xml");
    fs::write(&xml, encoded("<xml><records><record/></records></xml>", 3)).unwrap();
    let message = app.import_local_files(std::slice::from_ref(&xml));
    assert!(message.contains("导出为 RIS"), "{message}");
    fs::write(&xml, "<unrelated/>").unwrap();
    assert!(app.import_local_files(&[xml]).contains("无法识别的 XML 格式"));
    assert!(app.view.visible_papers.is_empty());
}

const BIB: &str = "@article(smith, title={Local study}, date={2024-06}, doi={10.1000/local}, language={english})";

/// 建立并选中目标目录。
fn select_folder(app: &mut AppState, name: &str) -> String {
    app.dispatch(UiAction::CreateFolder { name: name.into(), parent_id: String::new() });
    let id = app.view.folders.iter().find(|f| f.name == name).unwrap().id.clone();
    app.dispatch(UiAction::SelectFolder(Some(id.clone())));
    id
}

/// 同一文献以 UTF-16 文件、粘贴和文本文件导入。
#[test]
fn bib_file_and_paste_share_target_and_persist() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut app = AppState::open_library(root, root).unwrap();
    let a = select_folder(&mut app, "A");
    let path = root.join("导入.BIB");
    let bytes: Vec<_> = std::iter::once(0xfeff).chain(BIB.encode_utf16()).flat_map(u16::to_le_bytes).collect();
    fs::write(&path, bytes).unwrap();
    let msg = app.import_local_files(&[path]);
    assert!(msg.contains("新增 1"), "{msg}");
    assert_eq!(app.view.visible_papers.len(), 1);
    let b = select_folder(&mut app, "B");
    let msg = app.dispatch(UiAction::SubmitPasteBibtex(BIB.to_owned())).toast.unwrap();
    assert!(msg.contains("匹配 1"), "{msg}");
    assert_eq!(app.view.visible_papers.len(), 1);
    let txt = root.join("文献.txt");
    fs::write(&txt, BIB).unwrap();
    assert!(app.import_local_files(&[txt]).contains("匹配 1"));
    drop(app);
    let reopened = AppState::open_library(root, root).unwrap();
    assert_eq!(reopened.view.visible_papers.len(), 1);
    let row = &reopened.view.visible_papers[0];
    assert_eq!(row.year, Some(2024));
    assert_eq!(row.language, "english");
    assert!(row.folder_ids.contains(&a) && row.folder_ids.contains(&b));
}

/// 损坏、重复和成功文件都应有明确结果。
#[test]
fn import_counts_failures_and_duplicate_files_separately() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut app = AppState::open_library(root, root).unwrap();
    let broken = root.join("bad.pdf");
    fs::write(&broken, b"not a pdf").unwrap();
    let good = root.join("paper.pdf");
    let page = SamplePageSpec::new(595.0, 842.0, &["New article"]);
    fs::write(&good, build_sample_pdf("Paper", &[page], &[])).unwrap();
    let unsupported = root.join("other.xml");
    fs::write(&unsupported, "<unsupported/>").unwrap();
    let msg = app.import_local_files(&[broken, good.clone(), good, unsupported]);
    for detail in ["新增 1", "匹配 1", "失败 2", "bad.pdf", "other.xml"] {
        assert!(msg.contains(detail), "{msg}");
    }
    assert_eq!(app.view.visible_papers.len(), 1);
    let msg = app.dispatch(UiAction::SubmitPasteBibtex("unparseable".into())).toast.unwrap();
    assert!(msg.contains("没有解析到"), "{msg}");
}

/// RIS 与 CSL 的新增和重复导入均进入当前文件夹。
#[test]
fn ris_and_csl_keep_folder_membership_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
    let paths = [dir.path().join("sample.ris"), dir.path().join("sample.json")];
    fs::write(&paths[0], "TY  - JOUR\nTI  - Journal\nDO  - 10.1234/first\nER  -").unwrap();
    fs::write(&paths[1], r#"[{"type":"book","title":"Book","DOI":"10.1234/second"}]"#).unwrap();
    let first = select_folder(&mut app, "First");
    assert!(app.import_local_files(&paths).contains("新增 2 篇"));
    assert_eq!(app.view.visible_papers.len(), 2);
    let second = select_folder(&mut app, "Second");
    assert!(app.import_local_files(&paths).contains("匹配 2"));
    drop(app);
    let mut reopened = AppState::open_library(dir.path(), dir.path()).unwrap();
    assert_eq!(reopened.view.visible_papers.len(), 2);
    for id in [first, second] {
        reopened.dispatch(UiAction::SelectFolder(Some(id)));
        assert_eq!(reopened.view.visible_papers.len(), 2);
    }
}
