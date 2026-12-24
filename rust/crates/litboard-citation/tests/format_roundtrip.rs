//! 核对旧版 RIS 和 CSL-JSON 角色、日期、书章及期刊字段跨格式往返。
use litboard_citation::{JsonImportPayload, export_csl_json, export_ris, parse_json_import, parse_ris};

/// 紧凑日期保留精度，非法日期继续拒绝。
#[test]
fn ris_compact_dates_preserve_precision_and_validate() {
    for (input, expected) in [("20240229", "2024-02-29"), ("202406", "2024-06"), ("20230229", ""), ("202413", "")] {
        let source = format!("TY  - JOUR\nTI  - Synthetic\nDA  - {input}\nY2  - {input}\nER  -");
        let papers = parse_ris(&source);
        assert_eq!(papers[0].date, expected);
        assert_eq!(papers[0].access_date, expected);
        assert_eq!(papers[0].year, expected.get(..4).and_then(|year| year.parse().ok()));
    }
}

/// 作者、编者、译者和完整日期不因导出再导入丢失。
#[test]
fn csl_roles_dates_and_book_metadata_roundtrip() {
    let source = r#"{"id":"Book_01","type":"chapter","title":"Origins","publisher":"Press",
        "publisher-place":"Shenzhen","ISBN":["9781234567890"],"edition":2,"language":"en",
        "issued":{"date-parts":[[2024,3,8]]},"accessed":{"date-parts":[[2025,2]]},
        "author":[{"literal":"Research Team"}],"editor":[{"family":"Dale","given":"June"}],
        "translator":[{"literal":"张三"}],"page":"11-27","URL":"https://example.org/p"}"#;
    let Ok(JsonImportPayload::AppendPapers(first)) = parse_json_import(source) else { panic!() };
    let Ok(JsonImportPayload::AppendPapers(next)) = parse_json_import(&export_csl_json(&first)) else { panic!() };
    for paper in [&first[0], &next[0]] {
        assert_eq!(paper.creators.len(), 3);
        assert_eq!(paper.creators[2].creator_type, "translator");
        assert_eq!(paper.creators[0].name, "Research Team");
        assert_eq!(paper.date, "2024-03-08");
        assert_eq!(paper.access_date, "2025-02");
        assert_eq!(paper.entry_type, "incollection");
        assert_eq!(paper.isbn, "9781234567890");
        assert_eq!(paper.edition, "2");
        assert_eq!(paper.place, "Shenzhen");
        assert!(paper.key_pinned);
    }
}

/// 续行、编者、出版和访问日期必须保留。
#[test]
fn ris_multiline_and_metadata_roundtrip() {
    let source = "\u{feff}TY  - JOUR\rTI  - Demo\rAU  - Li, Min\rA2  - Wu, Xiao\rDA  - 2023/3/1/\rY2  - 2025/11\r\
        SN  - 1234-5678\rAB  - First\r  second\rKW  - term\rSP  - 11\rEP  - 23\rN1  - local note\rER  -";
    let first = parse_ris(source);
    assert_eq!(first.len(), 1);
    let next = parse_ris(&export_ris(&first));
    for paper in [&first[0], &next[0]] {
        assert_eq!(paper.creators[1].creator_type, "editor");
        assert_eq!(paper.date, "2023-03-01");
        assert_eq!(paper.access_date, "2025-11");
        assert_eq!(paper.issn, "1234-5678");
        assert_eq!(paper.abstract_text, "First second");
        assert_eq!(paper.pages, "11-23");
        assert_eq!(paper.notes, "local note");
    }
}
