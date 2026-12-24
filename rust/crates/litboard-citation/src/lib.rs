//! LitBoard 引文解析、导出与参考文献格式化（BibTeX / RIS / CSL-JSON / GB/T 7714）。

#![forbid(unsafe_code)]

pub mod bibtex;
pub mod csl;
mod csl_compile;
mod csl_document;
mod csl_guard;
mod csl_html;
mod csl_item;
mod csl_legacy;
mod csl_presets;
mod csl_suffix;
pub mod csl_xml;
pub mod ris;
pub mod rtf;

pub use bibtex::{export_bibtex, parse_bibtex};
pub use csl::{JsonImportPayload, export_csl_json, format_gbt7714, parse_json_import};
pub use csl_document::{CslCite, CslRendered, render_csl_document};
pub use csl_xml::{
    CslCitationFormat, CslStyle, format_csl_bibliography, format_csl_bibliography_rtf,
    format_csl_citation, format_csl_citation_rtf, parse_csl_xml, preset_csl_style,
};
pub use ris::{export_ris, parse_ris};
pub use rtf::{html_or_csl_to_rtf, html_or_csl_to_rtf_fragment};

#[cfg(test)]
mod tests {
    use super::*;

    /// 验证引文导入、RIS和CSL往返、国标及中文续行。
    #[test]
    fn bibtex_ris_and_csl_round_trip() {
        let bib = r#"@article{smith2025, title = {Rust Craft}, author = {Smith, Alice and Chen, Wei}, journal = {JSC}, year = {2025}, pages = {10-20}, doi = {10.1000/a}}"#;
        let parsed = parse_bibtex(bib);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].authors.len(), 2);
        assert!(format_gbt7714(&parsed[0]).contains("[J]. JSC, 2025: 10-20."));
        assert!(!format_gbt7714(&parsed[0]).contains("10.1000/a"));

        let ris = export_ris(&parsed);
        assert_eq!(parse_ris(&ris)[0].title, "Rust Craft");

        let csl = export_csl_json(&parsed);
        match parse_json_import(&csl).expect("csl") {
            JsonImportPayload::AppendPapers(list) => assert_eq!(list[0].title, "Rust Craft"),
            JsonImportPayload::ReplaceWorkspace(_) => panic!("CSL array must append, not replace"),
        }

        // UTF-8 中文续行与无尾空格 ER  - 不得 panic 且正确切分记录
        let utf8_ris = "TY  - JOUR\nTI  - 第一篇\n中文续行测试\nER  -\nTY  - CONF\nTI  - 第二篇\nER  - ";
        let items = parse_ris(utf8_ris);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "第一篇 中文续行测试");
        assert_eq!(items[1].title, "第二篇");
    }
}
