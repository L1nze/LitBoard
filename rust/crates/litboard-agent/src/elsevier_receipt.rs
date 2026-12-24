//! 输出预算内保留每个输入的真实抓取和事务结果。

use super::http::AbstractRecord;
use litboard_research::abstract_store::AbstractWriteReceipt;
use serde_json::{Value, json};

const OUTPUT_BYTES: usize = 11_500;

pub(super) struct Row {
    pub input: String,
    pub doi: Option<String>,
    pub status: &'static str,
    pub library: &'static str,
    pub saved: Option<AbstractWriteReceipt>,
    pub record: Option<AbstractRecord>,
}

impl Row {
    /// 初始化单项摘要抓取及写入回执。
    pub fn new(input: String) -> Self {
        Self { input, doi: None, status: "not_fetched", library: "not_updated", saved: None, record: None }
    }

    /// 生成含截断标记及事务计数的基础回执。
    fn base(&self, update: bool) -> Value {
        let input = clip(&self.input, 80);
        let mut row = json!({"input":input,"status":self.status,"library":if update { self.library } else { "not_requested" }});
        if input.len() < self.input.len() { row["input_truncated"] = json!(true); }
        if let Some(doi) = &self.doi {
            let short = clip(doi, 80);
            row["doi"] = json!(short);
            if short.len() < doi.len() { row["doi_truncated"] = json!(true); }
        }
        if let Some(saved) = &self.saved {
            row["updated"] = json!(saved.updated);
            row["preserved"] = json!(saved.preserved);
            row["conflicts"] = json!(saved.conflicts);
        }
        if self.record.is_some() { row["truncated"] = json!(true); }
        row
    }
}

/// 汇总抓取和写入结果并分配记录输出预算。
pub(super) fn report(rows: Vec<Row>, update: bool) -> Value {
    let updated: usize = rows.iter().filter_map(|row| row.saved.as_ref()).map(|saved| saved.updated).sum();
    let found = rows.iter().filter(|row| row.status == "found").count();
    let mut result = json!({"requested":rows.len(),"found":found,"updated":updated,"results":rows.iter().map(|row| row.base(update)).collect::<Vec<_>>()});
    let available = OUTPUT_BYTES.saturating_sub(result.to_string().len());
    let count = rows.iter().filter(|row| row.record.is_some()).count().max(1);
    let share = available / count;
    for (index, row) in rows.into_iter().enumerate() {
        if let Some(record) = row.record {
            attach_record(&mut result["results"][index], record, share);
        }
    }
    result
}

/// 按预算补充题录和摘要，标识截断状态。
fn attach_record(row: &mut Value, record: AbstractRecord, share: usize) {
    // 元数据和摘要各自按序列化字节预留空间；所有输入均有结果行。
    if share < 96 { return; }
    let fields = [("title", &record.title), ("publication_name", &record.publication_name), ("scopus_id", &record.scopus_id)];
    let mut remaining = share;
    let mut truncated = false;
    for (name, text) in fields {
        if text.is_empty() { continue; }
        let budget = (share / 5).min(remaining).saturating_sub(name.len() + 6);
        let short = clip(text, budget);
        truncated |= short.len() < text.len();
        if !short.is_empty() {
            row[name] = json!(short);
            remaining = remaining.saturating_sub(name.len() + 6 + escaped_len(short));
        }
    }
    let short = clip(&record.abstract_text, remaining.saturating_sub(15));
    truncated |= short.len() < record.abstract_text.len();
    row["abstract"] = json!(short);
    row["truncated"] = json!(truncated);
}

/// 按 JSON 转义字节预算截取完整字符。
fn clip(text: &str, budget: usize) -> &str {
    let mut used = 0;
    for (i, ch) in text.char_indices() {
        used += escaped_char_len(ch);
        if used > budget { return &text[..i]; }
    }
    text
}

/// 计算文本经 JSON 转义后的字节数。
fn escaped_len(text: &str) -> usize { text.chars().map(escaped_char_len).sum() }

/// 计算单字符经 JSON 转义后的字节数。
fn escaped_char_len(ch: char) -> usize {
    match ch {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        '\u{0}'..='\u{1f}' => 6,
        _ => ch.len_utf8(),
    }
}
