//! RIS 读写。保留续行、日期精度、创作者角色、图书与期刊标识和笔记。

use litboard_model::{PaperSnapshot, normalize_date, normalize_paper, parse_creator_name};
use serde_json::json;
use std::collections::BTreeMap;

const TYPES: &[(&str, &str)] = &[
    ("JOUR","article"), ("MGZN","article"), ("CONF","inproceedings"), ("CPAPER","inproceedings"),
    ("BOOK","book"), ("CHAP","incollection"), ("THES","phdthesis"), ("THES","mastersthesis"),
    ("RPRT","report"), ("NEWS","newspaper"), ("ELEC","webpage"), ("PAT","patent"), ("GEN","misc"),
];

/// 按标签分组，缺少 ER 时在下一条或文件结束时提交。
pub fn parse_ris(input: &str) -> Vec<PaperSnapshot> {
    let mut out = Vec::new();
    let mut draft = Draft::default();
    let mut last = "";
    for line in input.trim_start_matches('\u{feff}').split(['\n', '\r']).map(str::trim).filter(|s| !s.is_empty()) {
        let Some((tag, value)) = parse_line(line) else {
            if let Some(previous) = draft.0.get_mut(last).and_then(|v| v.last_mut()) {
                previous.push(' ');
                previous.push_str(line);
            }
            continue;
        };
        if tag == "TY" || tag == "ER" {
            draft.finish(&mut out);
            last = "";
            if tag == "ER" { continue; }
        }
        if tag == "TY" || draft.0.contains_key("TY") {
            draft.0.entry(tag.to_owned()).or_default().push(value.to_owned());
            last = tag;
        }
    }
    draft.finish(&mut out);
    out
}

/// 标签必须为两个 ASCII 字符。
fn parse_line(line: &str) -> Option<(&str, &str)> {
    let tag = line.get(..2)?;
    if !tag.bytes().all(|c| c.is_ascii_alphanumeric()) { return None; }
    Some((tag, line[2..].strip_prefix("  -")?.trim()))
}

/// 规范分隔式与紧凑式年月日。
pub(super) fn parse_date(input: &str) -> String {
    let input = input.trim();
    if matches!(input.len(), 6 | 8) && input.bytes().all(|b| b.is_ascii_digit()) {
        let mut date = format!("{}-{}", &input[..4], &input[4..6]);
        if input.len() == 8 { date.push_str(&format!("-{}", &input[6..])); }
        return normalize_date(&date);
    }
    let mut parts = input.split(['/', '-']);
    let mut date = parts.next().unwrap_or_default().to_string();
    for part in parts.take(2) {
        let Ok(n) = part.parse::<u32>() else { break };
        if n == 0 { break; }
        date.push_str(&format!("-{n:02}"));
    }
    normalize_date(&date)
}

#[derive(Default)]
struct Draft(BTreeMap<String, Vec<String>>);

impl Draft {
    /// 根据标签优先级读取首个非空值。
    fn first(&self, tags: &[&str]) -> String {
        tags.iter().find_map(|tag| self.0.get(*tag)?.iter().find(|s| !s.is_empty())).cloned().unwrap_or_default()
    }

    /// 每组重复标签取首个存在的标签序列。
    fn values(&self, tags: &[&str]) -> &[String] {
        tags.iter().find_map(|tag| self.0.get(*tag)).map(Vec::as_slice).unwrap_or_default()
    }

    /// 仅保留包含实际文献信息的记录。
    fn finish(&mut self, out: &mut Vec<PaperSnapshot>) {
        if self.0.is_empty() { return; }
        let draft = std::mem::take(self);
        let mut p: PaperSnapshot = serde_json::from_value(json!({"id":format!("p_ris_{}",out.len()+1)})).expect("paper");
        p.title = draft.first(&["TI","T1","CT"]);
        p.doi = draft.first(&["DO"]);
        for (role, tags) in [("author", ["AU","A1"]), ("editor", ["A2","ED"])] {
            for name in draft.values(&tags) {
                if let Some(mut c) = parse_creator_name(name) {
                    c.creator_type = role.to_owned();
                    p.creators.push(c);
                }
            }
        }
        if p.title.is_empty() && p.doi.is_empty() && p.creators.is_empty() { return; }
        draft.publication(&mut p);
        p.tags = draft.values(&["KW"]).to_vec();
        p.notes = draft.values(&["N1"]).join("\n\n");
        p.abstract_text = draft.first(&["AB","N2"]);
        p.url = draft.first(&["UR"]);
        normalize_paper(&mut p);
        out.push(p);
    }

    /// 区分 ISBN 和 ISSN，保留未识别日期。
    fn publication(&self, p: &mut PaperSnapshot) {
        let ty = self.first(&["TY"]).to_ascii_uppercase();
        p.entry_type = TYPES.iter().find(|(tag, _)| *tag == ty).map_or("misc", |(_, kind)| *kind).to_owned();
        if p.entry_type == "misc" && ty != "GEN" { p.source_type = ty; }
        let raw = self.first(&["DA","Y1","PY"]);
        p.date = parse_date(&raw);
        if p.date.is_empty() && !raw.is_empty() { p.bibtex_extra.insert("date_raw".into(), raw); }
        p.access_date = parse_date(&self.first(&["Y2","AD"]));
        p.venue = self.first(&["JO","JA","JF","T2","J1"]);
        p.volume = self.first(&["VL"]);
        p.issue = self.first(&["IS"]);
        p.pages = self.first(&["SP"]);
        let end = self.first(&["EP"]);
        if !p.pages.is_empty() && !end.is_empty() && p.pages != end { p.pages.push_str(&format!("-{end}")); }
        p.publisher = self.first(&["PB"]);
        p.place = self.first(&["CY"]);
        p.series = self.first(&["T3"]);
        p.language = self.first(&["LA"]);
        p.edition = self.first(&["ET"]);
        let sn = self.first(&["SN"]);
        let digits = sn.replace(['-', ' '], "");
        if matches!(p.entry_type.as_str(), "book" | "incollection") || digits.starts_with("978") || digits.starts_with("979") {
            p.isbn = sn;
        } else { p.issn = sn; }
    }
}

/// 将活动文献导出为多条 RIS。
pub fn export_ris(papers: &[PaperSnapshot]) -> String {
    papers.iter().filter(|p| p.deleted_at.is_none()).map(export_one).collect::<Vec<_>>().join("\n\n")
}

/// 清理换行，防止正文被当成下一条记录。
fn export_one(p: &PaperSnapshot) -> String {
    let mut lines = Vec::new();
    let mut add = |tag: &str, value: &str| {
        if !value.is_empty() { lines.push(format!("{tag}  - {}", value.replace(['\r','\n'], " "))); }
    };
    add("TY", TYPES.iter().find(|(_, ty)| *ty == p.entry_type).map_or("GEN", |(tag, _)| *tag));
    add("ID", if p.key.is_empty() { p.id.as_str() } else { &p.key });
    add("TI", &p.title);
    for name in &p.authors { add("AU", name); }
    for c in p.creators.iter().filter(|c| c.creator_type == "editor") {
        let parts = [c.family.as_str(), c.given.as_str()];
        let name = parts.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
        add("A2", if c.name.is_empty() { &name } else { &c.name });
    }
    let year = p.year.map(|y| y.to_string()).unwrap_or_default();
    let (start,end) = p.pages.split_once(['-', '–']).unwrap_or((&p.pages, ""));
    add("DA", if p.date.is_empty() { &year } else { &p.date });
    add("PY", &year);
    for (tag, field) in [("Y2",&p.access_date),("JO",&p.venue),("VL",&p.volume),("IS",&p.issue),
        ("PB",&p.publisher),("CY",&p.place),("T3",&p.series),("DO",&p.doi),("UR",&p.url),
        ("AB",&p.abstract_text),("LA",&p.language),("ET",&p.edition),("N1",&p.notes)] { add(tag,field); }
    add("SP",start.trim()); add("EP",end.trim());
    add("SN", if p.isbn.is_empty() { &p.issn } else { &p.isbn });
    for tag in &p.tags { add("KW", tag); }
    lines.push("ER  - ".into());
    lines.join("\n")
}
