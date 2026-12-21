//! 演示与大库基准工作区数据生成器（覆盖中英文文献、嵌套目录、批注、独立笔记与 50k 虚拟列表）。

use litboard_model::{
    AnnotationPositionSnapshot, AnnotationSnapshot, AttachmentSnapshot, FolderSnapshot,
    JournalRankSnapshot, NoteSnapshot, PaperSnapshot, WorkspaceSnapshot, normalize_paper,
};
use litboard_types::{AttachmentId, PaperId};
use litboard_ui::{FolderItemView, PaperRowView};
use std::collections::BTreeMap;

const SAMPLE_VENUES: [&str; 6] = [
    "Nature Machine Intelligence",
    "Journal of Systems Craft",
    "计算机学报",
    "软件学报",
    "IEEE TPAMI",
    "ACL Findings",
];

const SAMPLE_TAGS: [&str; 6] = ["Rust", "架构", "本地优先", "阅读器", "检索", "CPUI"];

/// 生成演示与基准共用的嵌套目录树视图。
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

/// 生成用于视图层的确定性合成文献行（兼容旧测试入口）。
pub fn build_synthetic_papers(count: usize) -> Vec<PaperRowView> {
    let ws = build_synthetic_workspace(count);
    crate::projection::project_workspace_papers(&ws)
}

/// 生成完整合成 `WorkspaceSnapshot`（大库 50k 模式精简附属结构以保持毫秒级构建）。
pub fn build_synthetic_workspace(count: usize) -> WorkspaceSnapshot {
    let folders = build_folder_snapshots();
    let rich = count <= 200;
    let papers: Vec<PaperSnapshot> = (0..count).map(|i| make_paper_snapshot(i, rich)).collect();
    let notes = if rich { build_sample_notes(&papers) } else { Vec::new() };
    WorkspaceSnapshot {
        papers,
        notes,
        folders,
        saved_searches: Vec::new(),
        tag_colors: BTreeMap::new(),
        tag_color_records: Vec::new(),
    }
}

/// 构造确定性嵌套目录快照。
fn build_folder_snapshots() -> Vec<FolderSnapshot> {
    vec![
        FolderSnapshot { id: "f_root".into(), name: "Rust 迁移研究".into(), parent_id: "".into(), sort_index: 0, updated_at: 1, deleted_at: None },
        FolderSnapshot { id: "f_ui".into(), name: "CPUI 与界面".into(), parent_id: "f_root".into(), sort_index: 1, updated_at: 1, deleted_at: None },
        FolderSnapshot { id: "f_storage".into(), name: "SQLite 与同步".into(), parent_id: "f_root".into(), sort_index: 2, updated_at: 1, deleted_at: None },
        FolderSnapshot { id: "f_reader".into(), name: "PDF/EPUB 阅读器".into(), parent_id: "f_ui".into(), sort_index: 3, updated_at: 1, deleted_at: None },
    ]
}

/// 构造单条确定性文献快照（在演示库内带真实年份峰值、分区、评分、附件与批注）。
fn make_paper_snapshot(idx: usize, rich: bool) -> PaperSnapshot {
    let year = sample_year(idx);
    let folder = match idx % 4 { 0 => "f_reader", 1 => "f_ui", _ => "f_storage" };
    let (title, authors) = bilingual_meta(idx);
    let id = PaperId::new(format!("p_syn_{:05}", idx + 1)).expect("synthetic id");
    let mut p: PaperSnapshot = serde_json::from_str(&format!(r#"{{"id":"{}"}}"#, id.as_str())).expect("paper");
    p.key = format!("litboard{year}_{:04}", idx + 1);
    p.key_pinned = true;
    p.title = title;
    p.authors = authors;
    p.year = Some(year);
    p.venue = SAMPLE_VENUES[idx % SAMPLE_VENUES.len()].to_owned();
    p.status = if idx.is_multiple_of(3) { "reading" } else { "unread" }.to_owned();
    p.rating = ((idx % 5) + 1) as i64;
    p.doi = if rich && idx % 9 == 8 { String::new() } else { format!("10.1000/litboard.{year}.{:04}", idx + 1) };
    p.url = if idx.is_multiple_of(2) { format!("https://doi.org/10.1000/litboard.{year}.{:04}", idx + 1) } else { String::new() };
    p.abstract_text = if rich && idx % 11 == 10 {
        String::new()
    } else {
        format!("合成摘要 #{}: 探讨纯 Rust CPU 渲染文献工作台、SQLite WAL 增量持久化与跨平台阅读体验。", idx + 1)
    };
    p.tags = vec![
        SAMPLE_TAGS[idx % SAMPLE_TAGS.len()].to_owned(),
        SAMPLE_TAGS[(idx + 2) % SAMPLE_TAGS.len()].to_owned(),
    ];
    p.folder_ids = if rich && idx == 35 { Vec::new() } else { vec!["f_root".into(), folder.into()] };
    p.journal_rank = Some(match idx % 6 {
        0 => JournalRankSnapshot { abbr: String::new(), jcr: "Q1".into(), cas: "1区".into(), cas_top: "中科院 Top".into(), xr: "1区".into(), xr_top: "Top".into(), beihe: String::new(), imf: Some(18.8), jci: Some(2.9), updated_at: Some(1) },
        1 => JournalRankSnapshot { abbr: String::new(), jcr: "Q1".into(), cas: "2区".into(), cas_top: String::new(), xr: "2区".into(), xr_top: String::new(), beihe: String::new(), imf: Some(6.2), jci: Some(1.3), updated_at: Some(1) },
        2 => JournalRankSnapshot { abbr: String::new(), jcr: String::new(), cas: String::new(), cas_top: String::new(), xr: String::new(), xr_top: String::new(), beihe: "北核".into(), imf: None, jci: None, updated_at: Some(1) },
        3 => JournalRankSnapshot { abbr: String::new(), jcr: "Q2".into(), cas: "2区".into(), cas_top: String::new(), xr: "2区".into(), xr_top: String::new(), beihe: "北核".into(), imf: Some(3.8), jci: None, updated_at: Some(1) },
        4 => JournalRankSnapshot { abbr: String::new(), jcr: "Q1".into(), cas: "1区".into(), cas_top: "中科院 Top".into(), xr: "1区".into(), xr_top: "Top".into(), beihe: String::new(), imf: Some(20.8), jci: Some(3.4), updated_at: Some(1) },
        _ => JournalRankSnapshot { abbr: String::new(), jcr: "Q1".into(), cas: "3区".into(), cas_top: String::new(), xr: "3区".into(), xr_top: String::new(), beihe: String::new(), imf: Some(3.7), jci: Some(0.95), updated_at: Some(1) },
    });
    if !idx.is_multiple_of(4) {
        p.pdf_file_name = format!("{}.pdf", p.key);
        p.pdf_path = format!("pdfs/{}.pdf", p.key);
        if rich {
            p.attachments.push(AttachmentSnapshot {
                id: AttachmentId::new(format!("att_{:05}", idx + 1)).expect("att id"),
                kind: "pdf".into(),
                file_name: p.pdf_file_name.clone(),
                path: p.pdf_path.clone(),
                fingerprint: String::new(), cloud_name: String::new(), sync_signature: String::new(),
                source_library_id: String::new(), zotero_key: None, cloud_hash: None, cloud_size: None,
                added_at: 1_700_000_000 + idx as i64,
            });
        }
    }
    if rich {
        enrich_rich_fields(&mut p, idx);
    }
    p
}

/// 为演示库前几篇文献补全阅读记录、笔记与 PDF 高亮批注。
fn enrich_rich_fields(p: &mut PaperSnapshot, idx: usize) {
    if idx < 8 {
        p.last_read_at = Some(1_735_000_000 - (idx as i64 * 3600));
    }
    if idx < 6 {
        p.notes = format!(
            "### 核心洞见 #{}\n> 纯 Rust **零 WebView** 渲染，`50k` 虚拟表滚动帧低至 `1.2ms`。\n- 支持 **SQLite WAL** 增量保存与离线全文检索\n- [x] 已验证国标 `GB/T 7714` 与 *APA* 引文导出",
            idx + 1
        );
        p.pdf_annotations.push(AnnotationSnapshot {
            id: format!("ann_{}_1", idx + 1),
            kind: "highlight".into(),
            color: if idx.is_multiple_of(2) { "#f59e0b".into() } else { "#3b66f5".into() },
            attachment_id: format!("att_{:05}", idx + 1),
            tags: vec!["重点".into()],
            text: "纯 CPU 增量光栅化在 50,000 篇文献虚拟表场景下依然保持单帧 1-3ms 丝滑响应。".into(),
            comment: "可用于论文实验对比章节引用。".into(),
            position: AnnotationPositionSnapshot {
                page_index: Some((idx % 4) as i64),
                rects: vec![[0.1, 0.2, 0.8, 0.25]],
                cfi: None, text_anchor: None, points: None,
            },
            created_at: 1_735_000_000, updated_at: 1_735_000_000,
            source_library_id: None, zotero_key: None, image_path: None,
            cloud_name: None, cloud_hash: None, cloud_size: None, source_status: None,
        });
    }
    normalize_paper(p);
}

/// 为演示库构造若干关联独立笔记。
fn build_sample_notes(papers: &[PaperSnapshot]) -> Vec<NoteSnapshot> {
    papers.iter().take(4).enumerate().map(|(i, p)| NoteSnapshot {
        id: format!("note_syn_{}", i + 1),
        paper_id: p.id.as_str().to_owned(),
        source_library_id: None, zotero_key: None,
        title: format!("方法拆解与复现清单 #{}", i + 1),
        content: format!("针对《{}》的实验配置与性能瓶颈记录：WAL 增量保存与 FTS5 索引均在本地完成。", p.title),
        format: "markdown".into(),
        source_markdown: None, source_html: None, source_meta: None, assets: None,
        created_at: 1_735_000_000 + i as i64, updated_at: 1_735_000_000 + i as i64, deleted_at: None,
    }).collect()
}

/// 生成带有 2024–2025 学术产出峰值的确定性发表年份分布。
fn sample_year(idx: usize) -> i64 {
    const YEARS: [i64; 18] = [
        2017, 2018, 2019, 2020, 2020, 2021, 2021, 2022, 2022,
        2023, 2023, 2023, 2024, 2024, 2024, 2024, 2025, 2025,
    ];
    YEARS[idx % YEARS.len()]
}

/// 生成中英文交替的学术标题与作者列表。
fn bilingual_meta(idx: usize) -> (String, Vec<String>) {
    if idx.is_multiple_of(2) {
        (
            format!("本地优先文献看板 Rust 架构与渲染实践 #{:04}", idx + 1),
            vec!["张三".into(), format!("李四{}", (idx % 9) + 1)],
        )
    } else {
        (
            format!("CPU-Rendered Native Academic Workspaces Study #{:04}", idx + 1),
            vec!["Smith, Alice".into(), format!("Chen, Wei{}", (idx % 9) + 1)],
        )
    }
}
