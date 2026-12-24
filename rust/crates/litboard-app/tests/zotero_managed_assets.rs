//! Zotero 多附件、批注资源与路径模式的隔离回归。
#![forbid(unsafe_code)]
#[allow(dead_code)]
mod common;
use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_ui::{SettingsAction, UiAction};
use std::{fs, path::{Path, PathBuf}};

/// 生成带同名跨库条目和多种资产的源库。
fn fixture(root: &Path) -> PathBuf {
    let dir = root.join("source");
    let db = common::create_sample_zotero_sqlite(&dir);
    rusqlite::Connection::open(db).unwrap().execute_batch(
        "ALTER TABLE libraries ADD COLUMN libraryType TEXT; UPDATE libraries SET libraryType='user'; INSERT INTO libraries VALUES(2,'group');
        ALTER TABLE items ADD COLUMN libraryID INTEGER DEFAULT 1;
        INSERT INTO itemTypes VALUES(2,'attachment'),(3,'annotation'),(4,'note');
        INSERT INTO items VALUES(11,2,'PDFKEY01',1),(12,2,'EPUBKEY1',1),(13,2,'WEBKEY01',1),(14,2,'PDFKEY02',1),
        (15,3,'ANNKEY01',1),(16,3,'ANNKEY02',1),(17,3,'ANNKEY03',1),(18,4,'NOTEKEY1',1),(20,1,'RELATED1',1),(21,1,'ZOTKEY01',2),(22,2,'GROUPPDF',2);
        INSERT INTO itemData VALUES(20,1,1),(21,1,1); ALTER TABLE itemAttachments ADD COLUMN linkMode INTEGER DEFAULT 0;
        INSERT INTO itemAttachments VALUES(11,10,'application/pdf','storage:one.pdf',0),(12,10,'application/epub+zip','storage:book.epub',0),
        (13,10,'text/html','storage:index.html',1),(14,10,'application/pdf','storage:two.pdf',0),(22,21,'application/pdf','storage:group.pdf',0);
        ALTER TABLE itemAnnotations ADD COLUMN position TEXT; ALTER TABLE itemAnnotations ADD COLUMN imageRelPath TEXT;
        INSERT INTO itemAnnotations VALUES(15,11,'1','#abcd00','one','first','iv','{\"pageIndex\":3,\"rects\":[[12,32,59,40]]}',NULL),
        (16,14,'3','#cec000','two','second','i','{\"pageIndex\":1,\"rects\":[[4,5,9,10]]}',NULL),
        (17,14,'4','#abcd00','','ink','1','{\"pageIndex\":1,\"paths\":[[2,3,4,5],[6,7,8,9]]}',NULL);
        INSERT INTO itemNotes VALUES(18,10,'note','<p><img src=\"picture.png\"></p>');
        CREATE TABLE creatorTypes(creatorTypeID INTEGER,creatorType TEXT); INSERT INTO creatorTypes VALUES(1,'editor');
        ALTER TABLE itemCreators ADD COLUMN creatorTypeID INTEGER DEFAULT 1;
        CREATE TABLE relations(subjectItemID INTEGER,objectItemID INTEGER); INSERT INTO relations VALUES(10,20);
        CREATE TABLE settings(key TEXT,value TEXT); INSERT INTO settings VALUES('tagColors','[{\"name\":\"Review\",\"color\":\"#ff0000\"}]');"
    ).unwrap();
    write_fixture_files(&dir);
    dir
}

/// 准备独立附件、快照页面及图片字节。
fn write_fixture_files(dir: &Path) {
    for (name, bytes) in [("storage/PDFKEY01/one.pdf", b"pdf-one".as_slice()), ("storage/PDFKEY02/two.pdf", b"pdf-two"),
        ("storage/EPUBKEY1/book.epub", b"epub"), ("storage/WEBKEY01/index.html", b"<p>snapshot</p>"),
        ("storage/WEBKEY01/res/style.css", b"p{}"), ("cache/library/ANNKEY02.png", b"annotation image"), ("storage/NOTEKEY1/picture.png", b"note image")] {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
}

/// 从真实设置入口导入指定资产模式。
fn import(root: &Path, dir: &Path, copy: bool) -> AppState {
    let mut app = AppState::open_library(&root.join("cfg"), &root.join("lib")).unwrap();
    app.view.settings.zotero_dir = dir.to_string_lossy().into_owned();
    app.view.settings.zotero_copy_files = copy;
    app.dispatch(UiAction::Settings(SettingsAction::ImportZotero));
    assert_eq!(app.view.visible_papers.len(), 2);
    app
}

/// 核对真实页码、跨附件归属、轨迹和源库元数据。
fn assert_annotations(ws: &litboard_model::WorkspaceSnapshot) {
    let paper = ws.papers.iter().find(|p| p.zotero_key == "ZOTKEY01").unwrap();
    assert_eq!(paper.creators[0].creator_type, "editor");
    assert_eq!(paper.attachments.len(), 4);
    assert_eq!(paper.related_ids.len(), 1);
    assert_eq!(ws.tag_colors.get("Review").map(String::as_str), Some("#ff0000"));
    let annotation = |key: &str| paper.pdf_annotations.iter().find(|a| a.zotero_key.as_deref() == Some(key)).unwrap();
    let first = annotation("ANNKEY01");
    let second = annotation("ANNKEY02");
    assert_eq!(first.position.page_index, Some(3));
    assert_eq!(first.position.rects, vec![[12.,32.,59.,40.]]);
    assert_ne!(first.attachment_id, second.attachment_id);
    assert_eq!(second.kind, "snapshot");
    assert_eq!(annotation("ANNKEY03").position.points.as_ref().unwrap(), &vec![[2.,3.],[4.,5.],[6.,7.],[8.,9.]]);
    assert_eq!(fs::read(second.image_path.as_ref().unwrap()).unwrap(), b"annotation image");
    let note = &ws.notes[0];
    assert!(note.source_html.as_deref().unwrap().contains("picture.png"));
    assert_eq!(fs::read(&note.assets.as_ref().unwrap()[0].path).unwrap(), b"note image");
}

/// 默认复制后迁移源目录仍能访问全部资产。
#[test]
fn managed_multi_assets_survive_source_move() {
    let temp = tempfile::tempdir().unwrap();
    let dir = fixture(temp.path());
    drop(import(temp.path(), &dir, true));
    fs::rename(&dir, dir.with_file_name("moved")).unwrap();
    let svc = WorkspaceService::open(&temp.path().join("cfg"), &temp.path().join("lib")).unwrap();
    assert_annotations(svc.workspace());
    let paper = svc.workspace().papers.iter().find(|p| p.zotero_key == "ZOTKEY01").unwrap();
    for asset in &paper.attachments {
        assert!(Path::new(&asset.path).exists());
        if asset.kind == "snapshot" { assert_eq!(fs::read(Path::new(&asset.path).join("res/style.css")).unwrap(), b"p{}"); }
    }
    assert_eq!(svc.workspace().papers.len(), 2);
}

/// 引用模式可升级为受管复制，并保留本地内容冲突。
#[test]
fn reference_then_copy_preserves_identity_and_conflicts() {
    let temp = tempfile::tempdir().unwrap();
    let dir = fixture(temp.path());
    drop(import(temp.path(), &dir, false));
    let read = || WorkspaceService::open(&temp.path().join("cfg"), &temp.path().join("lib")).unwrap();
    let first = read().workspace().papers.iter().find(|p| p.zotero_key == "ZOTKEY01").unwrap().attachments[0].clone();
    assert_eq!(Path::new(&first.path).canonicalize().unwrap(), dir.join("storage/PDFKEY01/one.pdf").canonicalize().unwrap());
    drop(import(temp.path(), &dir, true));
    fs::write(dir.join("storage/PDFKEY01/one.pdf"), b"different").unwrap();
    let app = import(temp.path(), &dir, true);
    assert!(app.view.settings.zotero_report.as_ref().unwrap().rows.iter().any(|r| r.category == "conflict" && r.key == "PDFKEY01"));
    let stored = read();
    let paper = stored.workspace().papers.iter().find(|p| p.zotero_key == "ZOTKEY01").unwrap();
    let att = paper.attachments.iter().find(|a| a.zotero_key.as_deref() == Some("PDFKEY01")).unwrap();
    assert_eq!(att.id, first.id);
    assert_eq!(fs::read(&att.path).unwrap(), b"pdf-one");
    assert_ne!(att.path, first.path);
    drop(stored);
    drop(app);
    fs::rename(&dir, dir.with_file_name("moved-again")).unwrap();
    assert_annotations(read().workspace());
}

/// 验证旧数字来源和旧附件ID可无重复升级。
#[test]
fn old_source_and_attachment_ids_are_reused() {
    let temp = tempfile::tempdir().unwrap();
    let dir = fixture(temp.path());
    drop(import(temp.path(), &dir, false));
    let mut svc = WorkspaceService::open(&temp.path().join("cfg"), &temp.path().join("lib")).unwrap();
    let mut ws = svc.workspace().clone();
    let paper = ws.papers.iter_mut().find(|p| p.zotero_key == "ZOTKEY01").unwrap();
    paper.source_library_id = "1".into();
    let old_id = paper.attachments[0].id.as_str().to_owned();
    paper.attachments[0].id = litboard_types::AttachmentId::new("zatt_PDFKEY01").unwrap();
    paper.attachments[0].source_library_id = "1".into();
    paper.attachments[0].zotero_key = None;
    for ann in &mut paper.pdf_annotations {
        ann.source_library_id = Some("1".into());
        if ann.attachment_id == old_id { ann.attachment_id = "zatt_PDFKEY01".into(); }
    }
    let version = svc.data_version().unwrap();
    svc.replace_all_if_unchanged(ws, version).unwrap();
    drop(svc);
    drop(import(temp.path(), &dir, true));
    let stored = WorkspaceService::open(&temp.path().join("cfg"), &temp.path().join("lib")).unwrap();
    let paper = stored.workspace().papers.iter().find(|p| p.zotero_key == "ZOTKEY01").unwrap();
    assert_eq!(paper.source_library_id, "zotero:1");
    assert_eq!(paper.attachments.len(), 4);
    assert_eq!(paper.attachments[0].id.as_str(), "zatt_PDFKEY01");
    assert_eq!(paper.pdf_annotations.len(), 3);
}

/// 迁移旧附件、纯链接与 Extra 题录。
#[test]
fn standalone_link_and_extra_survive_import() {
    let temp = tempfile::tempdir().unwrap();
    let dir = fixture(temp.path());
    rusqlite::Connection::open(dir.join("zotero.sqlite")).unwrap().execute_batch(
        "INSERT INTO items VALUES(31,2,'SINGLE01',1),(32,2,'LINK0001',1),(33,4,'TOPIC001',1);
        INSERT INTO itemNotes VALUES(33,NULL,'Standalone note','<p>Topic original</p>');
        INSERT INTO itemAttachments VALUES(31,NULL,'application/pdf','storage:standalone.pdf',0),(32,10,'','',3);
        INSERT INTO fields VALUES(4,'url'),(5,'extra');
        INSERT INTO itemDataValues VALUES(4,'https://example.invalid/legacy'),(5,'LitBoard Status: reading
LitBoard Rating: 4
LitBoard Markdown: b2xkIG5vdGU=
Unmapped text');
        INSERT INTO itemData VALUES(32,4,4),(10,5,5);"
    ).unwrap();
    let path = dir.join("storage/SINGLE01/standalone.pdf");
    fs::create_dir_all(path.parent().unwrap()).unwrap(); fs::write(&path, b"standalone").unwrap();
    let mut app = AppState::open_library(&temp.path().join("cfg"), &temp.path().join("lib")).unwrap();
    app.view.settings.zotero_dir = dir.to_string_lossy().into_owned();
    app.dispatch(UiAction::Settings(SettingsAction::ImportZotero));
    drop(app);
    let svc = WorkspaceService::open(&temp.path().join("cfg"), &temp.path().join("lib")).unwrap();
    let ws = svc.workspace();
    let standalone = ws.papers.iter().find(|p| p.zotero_key == "SINGLE01").unwrap();
    assert_eq!(std::fs::read(&standalone.attachments[0].path).unwrap(), b"standalone");
    let paper = ws.papers.iter().find(|p| p.attachments.len() == 4).unwrap();
    assert_eq!((&*paper.url, &*paper.status, paper.rating), ("https://example.invalid/legacy", "reading", 4));
    assert!(ws.notes.iter().any(|n| n.format == "markdown" && n.content == "old note"));
    assert!(ws.notes.iter().any(|n| n.paper_id.is_empty() && n.source_html.as_deref() == Some("<p>Topic original</p>")));
    assert_eq!(paper.bibtex_extra.get("extra").map(String::as_str), Some("Unmapped text"));
}
