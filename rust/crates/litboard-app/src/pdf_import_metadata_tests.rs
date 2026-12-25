//! 合成中英文 PDF 版面对照旧版离线元数据行为。

use super::{InspectedDocument, layout};
use litboard_model::PaperSnapshot;
use litboard_pdf_sys::RawTextLine;
use std::path::Path;

/// 首发引文和英文卷期页码应补全出版信息。
#[test]
fn publication_recovers_legacy_front_matter() {
    let paper = inspect(&[vec![
        row("题目：合成的本地出版信息", 20.0, 90.0),
        row("引用格式：张三．合成的本地出版信息[J]. Synthetic Journal, 2026, 50(8)", 9.0, 120.0),
        row("Vol 50, No 8, pp. 61–69", 9.0, 140.0),
        row("收稿日期：2025-12-01", 9.0, 160.0),
    ]]);
    assert_eq!(paper.venue, "Synthetic Journal");
    assert_eq!((paper.year, paper.volume.as_str(), paper.issue.as_str(), paper.pages.as_str()),
        (Some(2026), "50", "8", "61-69"));
    let paper = inspect(&[vec![row("网络首发时间 2026-07", 10.0, 20.0), row("页 61至69", 9.0, 40.0)]]);
    assert_eq!((paper.year, paper.pages.as_str()), (Some(2026), "61-69"));
    let paper = inspect(&[vec![row("收稿日期：2024-01-02", 10.0, 20.0)]]);
    assert_eq!(paper.year, Some(2024));
    let paper = inspect(&[vec![row("A synthetic paper", 20.0, 70.0), row("Introduction", 12.0, 100.0),
        row("Body text", 10.0, 120.0), row("收稿日期：2024-01-02", 10.0, 780.0)]]);
    assert_eq!(paper.year, Some(2024));
    let paper = inspect(&[vec![row("引用格式：合成文献. Synthetic Journal, 2023, 25(2)", 10.0, 20.0),
        row("2023.8Vol.25No.2 pp.4-16", 9.0, 40.0)]]);
    assert_eq!((paper.year, paper.volume.as_str(), paper.issue.as_str(), paper.pages.as_str()),
        (Some(2023), "25", "2", "4-16"));
    let paper = inspect(&[vec![row("Vol 50", 10.0, 20.0), row("No 8", 10.0, 40.0)]]);
    assert_eq!((paper.volume.as_str(), paper.issue.as_str()), ("50", "8"));
}

/// 参考文献与正文中的出版格式不得误填。
#[test]
fn publication_does_not_copy_cited_metadata() {
    let paper = inspect(&[vec![
        row("A synthetic research title", 20.0, 80.0),
        row("Abstract: Prior studies", 10.0, 120.0),
        row("1. Introduction", 12.0, 160.0),
        row("An earlier study in 2021年 reprinted Vol.4 No.3 pp. 1-2", 10.0, 180.0),
        row("References", 14.0, 650.0),
        row("[1] Study[J]. Other Journal, 2020, Vol.5 No.2", 9.0, 670.0),
        row("ISSN: 1234-5678", 9.0, 690.0),
    ]]);
    assert_eq!((paper.venue.as_str(), paper.year, paper.volume.as_str(), paper.issue.as_str(), paper.pages.as_str(), paper.issn.as_str()),
        ("", None, "", "", "", ""));
}

/// 英文跨页页眉卷期变化仍识别同一刊名。
#[test]
fn repeated_english_publication_header() {
    let first = vec![row("Synthetic Journal Vol 5 No 2 pp. 3-9", 9.0, 20.0),
        row("An independent synthetic paper", 20.0, 80.0), row("Introduction", 10.0, 120.0)];
    let second = vec![row("Synthetic Journal Vol 5 No 2", 9.0, 20.0),
        row("References", 14.0, 100.0), row("Other Journal Vol 4 No 3", 9.0, 120.0)];
    let paper = inspect(&[first, second]);
    assert_eq!((paper.venue.as_str(), paper.volume.as_str(), paper.issue.as_str(), paper.pages.as_str()),
        ("Synthetic Journal", "5", "2", "3-9"));
}

/// 构造指定文本、字号及纵向位置的版面行。
fn row(text: &str, size: f32, top: f64) -> RawTextLine {
    RawTextLine { text: text.into(), sizes: vec![size; text.chars().count()], bbox: [40.0, top, 550.0, top + f64::from(size)], quads: Vec::new(), font: String::new() }
}

/// 由合成页面版面提取新文献元数据。
fn inspect(pages: &[Vec<RawTextLine>]) -> PaperSnapshot {
    let document = InspectedDocument { layout: pages.iter().map(|page| layout::visual_lines(page)).collect(), ..Default::default() };
    let mut paper: PaperSnapshot = serde_json::from_str(r#"{"id":"layout"}"#).unwrap();
    document.fill_new_paper(&mut paper, Path::new("fixture.pdf"), "pdf");
    paper
}

/// 首发封面的分散标签、正文摘要和引用期刊字段。
#[test]
fn cnki_labeled_title_authors_and_abstract_across_pages() {
    let cover = vec![
        row("合成期刊", 9.0, 30.0), row("《合成期刊》网 络 首 发 论 文", 18.0, 100.0),
        row("题 目 ：合 成 文 献 的 版 面 元 数 据 识 别 作 者 ：张 三，李 四，王 五 DOI：10.1000/synthetic", 10.0, 150.0),
        row("网 络 首 发 日 期 ：2026-07-13", 10.0, 220.0),
        row("引用格式：张三，李四．合成文献[J/OL]．合成期刊.", 9.0, 245.0),
    ];
    let paper_page = vec![
        row("合成文献的版面元数据识别", 21.0, 100.0), row("张三，李四，王五", 12.0, 140.0),
        row("摘 要 ：本 文 识 别 中 英 文 元 数 据。", 9.0, 180.0), row("保 留 正 文。", 9.0, 194.0),
        row("关 键 词 ：不 应 入 摘 要", 9.0, 220.0),
    ];
    let paper = inspect(&[cover, paper_page]);
    assert_eq!(paper.title, "合成文献的版面元数据识别");
    assert_eq!(paper.authors, ["张三", "李四", "王五"]);
    assert_eq!(paper.abstract_text, "本文识别中英文元数据。 保留正文。");
    assert_eq!(paper.venue, "合成期刊");
    assert_eq!(paper.year, Some(2026));
}

/// 无标签作者、字号变化、卷期文章编号及重复期刊页眉。
#[test]
fn chinese_layout_recovers_title_superscript_names_and_article_code() {
    let cover = vec![row("《期刊》网络首发论文", 28.0, 80.0), row("投稿须知", 11.0, 130.0)];
    let header = || row("合 成 工 程 学 报 第 62 卷 第 11 期", 9.0, 20.0);
    let first = vec![
        header(), row("基于 HHO 算法的合成文献", 22.0, 90.0), row("离线元数据识别研究∗", 22.0, 115.0),
        row("1,21,2", 7.0, 144.0), row("张 微1 常 希 鹏1 李 响2 杨 绍 杰3", 14.0, 150.0),
        row("通信作者：王五", 8.0, 180.0), row("(1. 合成大学自动化学院)", 10.0, 167.0),
        row("摘要：合成摘要。", 9.0, 220.0), row("关键词：合成", 9.0, 250.0),
        row("中图分类号：TM 912 文献标识码：A 文章编号：1002-087 X(2026)11-1486-08", 9.0, 280.0),
        row("2026.8 Vol.62 No.11", 8.0, 750.0),
    ];
    let paper = inspect(&[cover, first, vec![header(), row("正文内容", 10.0, 70.0)]]);
    assert_eq!(paper.title, "基于 HHO 算法的合成文献离线元数据识别研究");
    assert_eq!(paper.authors, ["张微", "常希鹏", "李响", "杨绍杰"]);
    assert_eq!(paper.venue, "合成工程学报");
    assert_eq!((paper.year, paper.volume.as_str(), paper.issue.as_str(), paper.pages.as_str(), paper.issn.as_str()), (Some(2026), "62", "11", "1486-1493", "1002-087X"));
}

/// 西文折行标题保留词间空格，Last, First 形式与作者栏机构分离。
#[test]
fn english_layout_preserves_title_words_and_comma_names() {
    let paper = inspect(&[vec![
        row("Synthetic Journal of Metadata", 9.0, 20.0),
        row("An Offline Approach to Scientific", 22.0, 90.0), row("Document Metadata Extraction", 22.0, 120.0),
        row("Brown, Alice; Smith, Bob", 14.0, 155.0), row("Department of Computer Science", 10.0, 179.0),
        row("Abstract", 11.0, 220.0), row("This is a synthetic abstract.", 10.0, 235.0),
        row("Key words: synthetic document", 10.0, 260.0), row("1. Introduction", 12.0, 300.0),
    ]]);
    assert_eq!(paper.title, "An Offline Approach to Scientific Document Metadata Extraction");
    assert_eq!(paper.authors, ["Brown, Alice", "Smith, Bob"]);
    assert_eq!(paper.abstract_text, "This is a synthetic abstract.");
}

/// 真正的合成 PDF 字节通过后端抽取，验证中文标签和英文内容进入建条契约。
#[test]
fn actual_pdf_backend_extracts_chinese_label_and_english_title() {
    use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
    let examples = [
        (vec!["题 目 ：合 成 文 献 元 数 据 识 别", "作者：张三，李四", "摘要：本 文 为 合 成 样 本。", "关键词：样本"], "合成文献元数据识别", 2),
        (vec!["An English Synthetic Document", "Authors: Smith, Alice; Brown, Bob", "Abstract: Offline abstract.", "Keywords: example"], "An English Synthetic Document", 2),
    ];
    for (lines, title, count) in examples {
        let bytes = build_sample_pdf("Internal PDF title", &[SamplePageSpec::new(595.0, 842.0, &lines)], &[]);
        let document = super::inspect_document("pdf", &bytes).unwrap();
        let mut paper: PaperSnapshot = serde_json::from_str(r#"{"id":"real_layout"}"#).unwrap();
        document.fill_new_paper(&mut paper, Path::new("generated.pdf"), "pdf");
        assert_eq!(paper.title, title);
        assert_eq!(paper.authors.len(), count);
        assert!(!paper.abstract_text.is_empty());
    }
}

/// 旧版扫描前五页，补上参考文献章节过滤并优先明确 DOI 标签。
#[test]
fn doi_prefers_labeled_value_and_excludes_references() {
    let pages = vec![vec!["Title", "https://example.invalid/10.1000/cited"], vec!["Cover notice"],
        vec!["DOI：10.1000/actual", "References", "10.1000/reference"]];
    assert_eq!(super::doi_from_front(&pages).as_deref(), Some("10.1000/actual"));
    for heading in ["References", "5 References", "参 考 文 献", "3. 参考文献："] {
        let pages = vec![vec!["Another title"], vec![heading, "DOI: 10.1000/reference"]];
        assert_eq!(super::doi_from_front(&pages), None);
    }
}

/// 正文/文件名占位可以用于本地标题，查询入口只返回可信题名。
#[test]
fn lookup_title_requires_trusted_metadata_or_layout() {
    let plain = vec![row("A paragraph of unrelated body text", 10.0, 120.0), row("Another sentence", 10.0, 140.0)];
    let mut document = InspectedDocument { layout: vec![layout::visual_lines(&plain)], ..Default::default() };
    assert!(document.lookup_title().is_none());
    let empty = InspectedDocument::default();
    let mut fallback: PaperSnapshot = serde_json::from_str(r#"{"id":"fallback"}"#).unwrap();
    empty.fill_new_paper(&mut fallback, Path::new("private_filename.pdf"), "pdf");
    assert_eq!(fallback.title, "private filename");
    assert!(empty.lookup_title().is_none());
    for invalid in ["untitled", "C:\\documents\\paper.pdf", "paper.pdf", "摘要：正文内容"] {
        document.title = invalid.into();
        assert!(document.lookup_title().is_none(), "{invalid}");
    }
    document.title = "A Genuine Document Property Title".into();
    assert_eq!(document.lookup_title().as_deref(), Some("A Genuine Document Property Title"));
    document.title.clear();
    document.layout = vec![layout::visual_lines(&[
        row("An Explicitly Structured Research Title", 22.0, 80.0), row("Alice Brown", 12.0, 115.0),
        row("Abstract: Research summary", 10.0, 140.0),
    ])];
    assert_eq!(document.lookup_title().as_deref(), Some("An Explicitly Structured Research Title"));
    document.layout = vec![layout::visual_lines(&[row("题 目 ：合 成 文 献 标 题", 10.0, 70.0)])];
    assert_eq!(document.lookup_title().as_deref(), Some("合成文献标题"));
}

/// 大写西文姓氏列表保持每个完整姓名。
#[test]
fn western_surnames_and_given_names() {
    assert_eq!(super::split_authors("LIU Suzhen, DU Zhaokang"), ["Liu, Suzhen", "Du, Zhaokang"]);
    assert_eq!(super::split_authors("Chen, Wei"), ["Chen, Wei"]);
}

/// 检索题名不附带未标注的后续作者和正文行。
#[test]
fn query_excludes_following_unlabeled_lines() {
    let lines = [
        row("Title: The confirmed public title", 12.0, 80.0),
        row("Alice Brown", 12.0, 100.0),
        row("Private text not meant for lookup", 12.0, 120.0),
    ];
    let doc = InspectedDocument { layout: vec![layout::visual_lines(&lines)], ..Default::default() };
    assert_eq!(doc.lookup_title().as_deref(), Some("The confirmed public title"));
}

/// 首字下沉、版权页脚和 LaTeX 模板页眉不得污染标题与期刊。
#[test]
fn dropcap_copyright_and_latex_header_are_filtered() {
    let dropcap = RawTextLine {
        text: "A UTONOMOUS driving and intelligent vehicles".into(),
        sizes: [vec![32.0], vec![10.0; 43]].concat(),
        bbox: [40.0, 260.0, 280.0, 272.0], quads: Vec::new(), font: String::new(),
    };
    let ieee = vec![
        row("JOURNAL OF LATEX CLASS FILES, VOL. 14, NO. 8, AUGUST 2021", 8.0, 20.0),
        row("Milestones in Autonomous Driving and Intelligent Vehicles", 22.0, 70.0),
        row("Long Chen, Senior Member, IEEE, Yuchen Li, Fellow, IEEE", 11.0, 110.0),
        row("Abstract—We survey autonomous driving.", 9.0, 160.0),
        dropcap,
        row("978-1-7281-6207-2/21/$31.00 ©2021 IEEE", 26.0, 760.0),
    ];
    let paper = inspect(&[ieee.clone(), ieee]);
    assert_eq!(paper.title, "Milestones in Autonomous Driving and Intelligent Vehicles");
    assert_eq!(paper.authors, ["Long Chen", "Yuchen Li"]);
    assert!(paper.venue.is_empty());
    assert_eq!(super::rules::clean_title("Hybrid Control in <italic>n</italic>-Dimensional Spaces"), "Hybrid Control in n-Dimensional Spaces");
    assert_eq!(super::rules::extract_arxiv_id("arXiv:2305.02705v1 [cs.RO]"), Some("2305.02705".into()));
}

/// 中文艺术字刊头应识别为期刊而非标题，占位作者 CNKI 须被过滤。
#[test]
fn chinese_masthead_becomes_venue_and_placeholder_author_is_skipped() {
    let cnki = vec![
        row("航 空 学 报", 32.0, 20.0),
        row("Jun. 15 2023 Vol. 44 No. 11", 9.0, 45.0),
        row("基于强化学习的禁飞区绕飞智能制导技术", 20.0, 90.0),
        row("惠俊鹏1，*，汪韧2，郭继峰1", 12.0, 125.0),
        row("摘 要：提出一种强化学习绕飞方法。", 9.0, 160.0),
    ];
    let doc = InspectedDocument { layout: vec![layout::visual_lines(&cnki)], author: "CNKI".into(), ..Default::default() };
    let mut zh: PaperSnapshot = serde_json::from_str(r#"{"id":"zh"}"#).unwrap();
    doc.fill_new_paper(&mut zh, Path::new("paper.pdf"), "pdf");
    assert_eq!((zh.title.as_str(), zh.venue.as_str(), zh.year), ("基于强化学习的禁飞区绕飞智能制导技术", "航空学报", Some(2023)));
    assert_eq!(zh.authors, ["惠俊鹏", "汪韧", "郭继峰"]);
}

/// 行内 IEEE DOI、超链接 DOI/arXiv 及无层级正文通知应准确识别与回退。
#[test]
fn inline_doi_links_and_non_academic_notice_fallback() {
    assert_eq!(super::rules::extract_inline_doi("Digital Object Identifier 10.1109/TCST.2023.3312798").as_deref(), Some("10.1109/TCST.2023.3312798"));
    assert_eq!(super::rules::extract_inline_doi("978-1-7281-6207-2/21/$31.00 ©2021 IEEE | DOI: 10.1109/ICPS49255.2021.9468222").as_deref(), Some("10.1109/ICPS49255.2021.9468222"));
    assert_eq!(super::rules::extract_doi_from_uri("https://doi.org/10.1109/TCST.2023.3312798 ").as_deref(), Some("10.1109/TCST.2023.3312798"));
    assert_eq!(super::rules::extract_doi_from_uri("https://doi.org/中文 "), None);
    assert_eq!(super::rules::extract_arxiv_id("https://arxiv.org/pdf/2305.02705v2.pdf").as_deref(), Some("2305.02705"));
    assert_eq!(super::rules::extract_arxiv_id("arXiv: preprint arXiv:2305.02705.").as_deref(), Some("2305.02705"));
    assert_eq!(super::rules::extract_arxiv_id("arXiv:2305.02705v"), None);
    assert!(!super::layout::author_band_noise("Susan Smith, Francesca Rossi"));
    assert!(!super::rules::is_chinese_journal_masthead("数据科学"));
    assert!(super::rules::is_chinese_journal_masthead("航空学报"));
    let notice = vec![
        row("（保密处 2026", 12.0, 40.0),
        row("年 12 月发布）", 12.0, 40.0),
        row("近年来，境外间谍情报机关频繁通过网络渠道实施勾连渗透，科研人员需严守保密底线。", 12.0, 90.0),
        row("相关典型案例警示我们要提高警惕，严禁在互联网终端处理涉密数据。", 12.0, 115.0),
        row("1", 9.0, 790.0),
    ];
    let notice_p2 = vec![row("经国家安全机关核查，“小卓”实为境外某国间谍情报", 12.0, 60.0)];
    let doc = InspectedDocument { layout: vec![layout::visual_lines(&notice), layout::visual_lines(&notice_p2)], ..Default::default() };
    let mut paper: PaperSnapshot = serde_json::from_str(r#"{"id":"notice"}"#).unwrap();
    doc.fill_new_paper(&mut paper, Path::new("案例警示教育之认清网络勾连陷阱.pdf"), "pdf");
    assert_eq!(paper.title, "案例警示教育之认清网络勾连陷阱");
    assert_eq!(crate::live_enrich_http::clean_remote_title("Control in\n  <i>n</i>\n  -Dimensional Spaces"), "Control in n-Dimensional Spaces");
    assert_eq!(crate::live_enrich_http::clean_remote_title("<i>n</i> - a review\nNext"), "n - a review Next");
}
