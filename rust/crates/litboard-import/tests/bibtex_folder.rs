//! BibTeX 文件编码与目标文件夹导入回归测试。

use litboard_import::{decode_bibtex, import_bibtex_into_folder};
use litboard_model::WorkspaceSnapshot;

/// 验证UTF-8与带BOM的UTF-16解码及错码拒绝。
#[test]
fn decodes_utf8_and_bom_utf16_and_rejects_invalid_encoding() {
    let bib = "@article{a,title={合成文献}}";
    assert_eq!(decode_bibtex(bib.as_bytes()).unwrap(), bib);
    let mut utf8 = vec![0xef, 0xbb, 0xbf];
    utf8.extend_from_slice(bib.as_bytes());
    assert_eq!(decode_bibtex(&utf8).unwrap(), bib);
    for little_endian in [true, false] {
        let mut bytes = if little_endian {
            vec![0xff, 0xfe]
        } else {
            vec![0xfe, 0xff]
        };
        for unit in bib.encode_utf16() {
            bytes.extend(if little_endian {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        assert_eq!(decode_bibtex(&bytes).unwrap(), bib);
    }
    assert!(decode_bibtex(&[0xff]).is_err());
    assert!(decode_bibtex(&[0xff, 0xfe, 0x61]).is_err());
    assert!(decode_bibtex(&[0xff, 0xfe, 0x00, 0xd8]).is_err());
}

/// 验证新文献及匹配文献仅加入有效目标目录。
#[test]
fn new_and_matched_entries_join_only_valid_target_folders() {
    let mut ws: WorkspaceSnapshot = serde_json::from_str(
        r#"{"folders":[
        {"id":"a","name":"A"}, {"id":"b","name":"B"},
        {"id":"deleted","name":"Deleted","deletedAt":1}
    ]}"#,
    )
    .unwrap();
    let bib = "@article{a,title={Folder Target Paper},doi={10.1234/a}}";
    assert_eq!(import_bibtex_into_folder(&mut ws, bib, Some("a")).added, 1);
    for folder in ["b", "b", "missing", "deleted", ""] {
        assert_eq!(
            import_bibtex_into_folder(&mut ws, bib, Some(folder)).merged,
            1
        );
    }
    assert_eq!(ws.papers[0].folder_ids, ["a", "b"]);
    let invalid = "@article{b,title={Another Paper},doi={10.1234/b}}";
    assert_eq!(
        import_bibtex_into_folder(&mut ws, invalid, Some("missing")).added,
        1
    );
    assert!(ws.papers[1].folder_ids.is_empty());
}
