//! RIS 解析与导出（对齐 `js/ris.js`）。

use litboard_model::{PaperSnapshot, normalize_paper};
use litboard_types::PaperId;

/// 解析 RIS 文本为规范化文献列表。
pub fn parse_ris(input: &str) -> Vec<PaperSnapshot> {
    let mut out = Vec::new();
    let mut current: Option<RisDraft> = None;
    for line in input.lines() {
        let trimmed = line.trim_start();
        let Some((tag, val)) = parse_ris_line(trimmed) else { continue };
        if tag == "TY" {
            if let Some(draft) = current.take() {
                out.push(draft.finish(out.len()));
            }
            current = Some(RisDraft::new(val));
        } else if tag == "ER" {
            if let Some(draft) = current.take() {
                out.push(draft.finish(out.len()));
            }
        } else if let Some(draft) = current.as_mut() {
            draft.apply(tag, val);
        }
    }
    if let Some(draft) = current {
        out.push(draft.finish(out.len()));
    }
    out
}

/// 安全解析单行 RIS `TAG  - value`（支持无尾空格的 `ER  -` 且避免多字节 UTF-8 切片越界）。
fn parse_ris_line(line: &str) -> Option<(&str, &str)> {
    let bytes = line.as_bytes();
    if bytes.len() < 5 || !bytes[0].is_ascii_alphanumeric() || !bytes[1].is_ascii_alphanumeric() {
        return None;
    }
    if bytes.get(2..6) == Some(b"  - ") {
        return Some((&line[..2], line[6..].trim()));
    }
    if &bytes[2..5] == b"  -" && line[5..].trim().is_empty() {
        return Some((&line[..2], ""));
    }
    None
}

#[derive(Default)]
struct RisDraft {
    entry_type: String,
    title: String,
    authors: Vec<String>,
    year: Option<i64>,
    venue: String,
    volume: String,
    issue: String,
    sp: String,
    ep: String,
    doi: String,
    abstract_text: String,
    tags: Vec<String>,
}

impl RisDraft {
    fn new(ty: &str) -> Self {
        let entry_type = match ty.to_ascii_uppercase().as_str() {
            "CONF" | "CPAPER" => "inproceedings",
            "BOOK" => "book",
            "CHAP" => "incollection",
            "THES" => "phdthesis",
            "RPRT" => "report",
            _ => "article",
        };
        Self { entry_type: entry_type.to_owned(), ..Self::default() }
    }

    fn apply(&mut self, tag: &str, val: &str) {
        match tag {
            "TI" | "T1" if self.title.is_empty() => self.title = val.to_owned(),
            "AU" | "A1" => self.authors.push(val.to_owned()),
            "PY" | "Y1" if self.year.is_none() => {
                self.year = val.get(..4).and_then(|s| s.parse::<i64>().ok());
            }
            "JO" | "JF" | "T2" if self.venue.is_empty() => self.venue = val.to_owned(),
            "VL" => self.volume = val.to_owned(),
            "IS" => self.issue = val.to_owned(),
            "SP" => self.sp = val.to_owned(),
            "EP" => self.ep = val.to_owned(),
            "DO" => self.doi = val.to_owned(),
            "AB" | "N2" => self.abstract_text = val.to_owned(),
            "KW" => self.tags.push(val.to_owned()),
            _ => {}
        }
    }

    fn finish(self, seq: usize) -> PaperSnapshot {
        let id = PaperId::new(format!("p_ris_{}", seq + 1)).expect("ris id");
        let mut p: PaperSnapshot = serde_json::from_value(serde_json::json!({"id": id.as_str()})).expect("base");
        p.entry_type = self.entry_type;
        p.title = self.title;
        p.authors = self.authors;
        p.year = self.year;
        p.venue = self.venue;
        p.volume = self.volume;
        p.issue = self.issue;
        p.pages = if !self.sp.is_empty() && !self.ep.is_empty() { format!("{}-{}", self.sp, self.ep) } else { self.sp };
        p.doi = self.doi;
        p.abstract_text = self.abstract_text;
        p.tags = self.tags;
        normalize_paper(&mut p);
        p
    }
}

/// 将文献列表导出为 RIS 文本。
pub fn export_ris(papers: &[PaperSnapshot]) -> String {
    papers.iter().filter(|p| p.deleted_at.is_none()).map(|p| {
        let mut lines = vec![format!("TY  - {}", if p.entry_type == "inproceedings" { "CONF" } else { "JOUR" })];
        lines.push(format!("TI  - {}", p.title));
        for a in &p.authors { lines.push(format!("AU  - {a}")); }
        if let Some(y) = p.year { lines.push(format!("PY  - {y}")); }
        if !p.venue.is_empty() { lines.push(format!("JO  - {}", p.venue)); }
        if !p.doi.is_empty() { lines.push(format!("DO  - {}", p.doi)); }
        lines.push("ER  - ".to_owned());
        lines.join("\n")
    }).collect::<Vec<_>>().join("\n\n")
}
