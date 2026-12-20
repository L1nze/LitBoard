//! 阶段 1 合成工作区数据生成器（覆盖中英文文献、嵌套目录与大库基准）。

use litboard_types::PaperId;
use litboard_ui::{FolderItemView, PaperRowView};

const SAMPLE_VENUES: [&str; 6] = [
    "Nature Machine Intelligence",
    "Journal of Systems Craft",
    "计算机学报",
    "软件学报",
    "IEEE TPAMI",
    "ACL Findings",
];

const SAMPLE_TAGS: [&str; 6] = ["Rust", "架构", "本地优先", "阅读器", "检索", "CPUI"];

/// 生成阶段 1 演示与基准共用的嵌套目录树。
pub fn build_synthetic_folders(paper_count: usize) -> Vec<FolderItemView> {
    let half = paper_count / 2;
    let quarter = paper_count / 4;
    vec![
        FolderItemView { id: "f_root".into(), name: "Rust 迁移研究".into(), parent_id: "".into(), count: paper_count },
        FolderItemView { id: "f_ui".into(), name: "CPUI 与界面".into(), parent_id: "f_root".into(), count: half },
        FolderItemView { id: "f_storage".into(), name: "SQLite 与同步".into(), parent_id: "f_root".into(), count: paper_count.saturating_sub(half) },
        FolderItemView { id: "f_reader".into(), name: "PDF/EPUB 阅读器".into(), parent_id: "f_ui".into(), count: quarter },
    ]
}

/// 生成指定数量的合成文献行，支持交互演示与 50k 虚拟列表基准。
pub fn build_synthetic_papers(count: usize) -> Vec<PaperRowView> {
    (0..count).map(make_synthetic_paper).collect()
}

/// 构造单条确定性合成文献。
fn make_synthetic_paper(idx: usize) -> PaperRowView {
    let year = 2016 + (idx % 11) as i64;
    let folder = match idx % 4 { 0 => "f_reader", 1 => "f_ui", _ => "f_storage" };
    let (title, authors) = bilingual_meta(idx);
    PaperRowView {
        id: PaperId::new(format!("p_syn_{:05}", idx + 1)).expect("synthetic id"),
        citekey: format!("litboard{year}_{:04}", idx + 1),
        title,
        authors,
        year: Some(year),
        venue: SAMPLE_VENUES[idx % SAMPLE_VENUES.len()].to_owned(),
        status: if idx.is_multiple_of(3) { "reading" } else { "unread" }.to_owned(),
        doi: format!("10.1000/litboard.{year}.{:04}", idx + 1),
        abstract_text: format!("合成摘要 #{}: 验证 CPUI 文献表、文件夹树、详情抽屉与设置弹窗交互。", idx + 1),
        tags: vec![SAMPLE_TAGS[idx % SAMPLE_TAGS.len()].to_owned(), SAMPLE_TAGS[(idx + 2) % SAMPLE_TAGS.len()].to_owned()],
        folder_ids: vec!["f_root".into(), folder.into()],
    }
}

/// 生成中英文交替的合成标题与作者。
fn bilingual_meta(idx: usize) -> (String, String) {
    if idx.is_multiple_of(2) {
        (format!("本地优先文献看板 Rust 架构实践 #{:04}", idx + 1), format!("张三, 李四{}", (idx % 9) + 1))
    } else {
        (format!("CPU-Rendered Native Desktop Workspaces Study #{:04}", idx + 1), format!("Smith, Alice; Chen, Wei{}", (idx % 9) + 1))
    }
}
