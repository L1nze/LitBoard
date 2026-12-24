//! 调研库纯函数规范化：DOI、OpenAlex/中文原生号、标题键与倒排摘要。

use crate::models::{ExtId, ResearchWork};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};

static LOCAL_ID_SEQ: AtomicU64 = AtomicU64::new(1);

/// 生成不冲突的本地代理 ID（`local:<16位十六进制>`）。
pub fn generate_local_id() -> String {
    let seq = LOCAL_ID_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mixed = nanos ^ seq.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    format!("local:{mixed:016x}")
}

/// 规范化 DOI：去掉 `doi:` 与 `doi.org/` 前缀，统一小写并校验 `10.<digits>/<suffix>`。
pub fn normalize_doi(raw: &str) -> String {
    let mut s = raw.trim();
    if let Some(rest) = strip_prefix_ci(s, "doi:") {
        s = rest.trim();
    }
    for prefix in ["https://doi.org/", "http://doi.org/", "https://dx.doi.org/", "http://dx.doi.org/", "doi.org/", "dx.doi.org/"] {
        if let Some(rest) = strip_prefix_ci(s, prefix) {
            s = rest.split(['?', '#']).next().unwrap_or("");
            break;
        }
    }
    let lower = s.trim().to_ascii_lowercase();
    if is_valid_doi(&lower) { lower } else { String::new() }
}

/// 检查字符串是否满足基本 DOI 结构 `10.<数字>/<非空非空白后缀>`。
fn is_valid_doi(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("10.") else { return false };
    let Some((reg, suffix)) = rest.split_once('/') else { return false };
    !reg.is_empty()
        && reg.chars().all(|c| c.is_ascii_digit())
        && !suffix.is_empty()
        && !suffix.chars().any(char::is_whitespace)
}

/// 提取 OpenAlex 作品号（`W<数字>`），支持完整官方链接或短号。
pub fn openalex_work_id(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    let candidate = strip_prefix_ci(trimmed, "https://openalex.org/")
        .or_else(|| strip_prefix_ci(trimmed, "http://openalex.org/"))
        .unwrap_or(trimmed);
    let upper = candidate.to_ascii_uppercase();
    if upper.starts_with('W') && upper.len() > 1 && upper[1..].chars().all(|c| c.is_ascii_digit()) {
        upper
    } else {
        String::new()
    }
}

/// 规范化中文来源原生编号（`cnki`/`wanfang`/`cqvip`/`pubscholar`）。
pub fn normalize_chinese_id(kind: &str, raw: &str) -> String {
    let kind_lc = kind.trim().to_ascii_lowercase();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let prefix = format!("{kind_lc}:");
    let bare = strip_prefix_ci(trimmed, &prefix).unwrap_or(trimmed).trim();
    match kind_lc.as_str() {
        "cnki" => normalize_cnki_id(bare),
        "wanfang" => normalize_wanfang_id(bare),
        "cqvip" => normalize_cqvip_id(bare),
        "pubscholar" => normalize_opaque_token(bare),
        _ => String::new(),
    }
}

/// 规范化知网记录号（如 `CJFD.ABC123` -> `CJFQ.ABC123`，学位论文剥 `.NH`）。
fn normalize_cnki_id(bare: &str) -> String {
    let Some((db_raw, file_raw)) = bare.split_once('.') else { return String::new() };
    let db = db_raw.chars().take(4).collect::<String>().to_ascii_uppercase();
    if db.len() != 4 || !db.chars().all(|c| c.is_ascii_uppercase()) {
        return String::new();
    }
    let db_norm = if db == "CJFD" { "CJFQ".to_string() } else { db };
    let mut name = file_raw.to_ascii_uppercase();
    if matches!(db_norm.as_str(), "CMFD" | "CDFD" | "CDMD") {
        name = name.trim_end_matches(".NH").to_string();
    }
    if name.is_empty() || name.len() > 128 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return String::new();
    }
    format!("{db_norm}.{name}")
}

/// 规范化万方记录号（保留类型小写及大小写敏感标识）。
fn normalize_wanfang_id(bare: &str) -> String {
    let Some((kind_raw, token)) = bare.split_once(['_', '.']) else { return String::new() };
    let kind = kind_raw.to_ascii_lowercase();
    let allowed = matches!(
        kind.as_str(),
        "periodical" | "thesis" | "conference" | "patent" | "standard" | "nstr" | "cstad" | "claw" | "nstlqk" | "nstlhy"
    );
    let clean = normalize_opaque_token(token);
    if allowed && !clean.is_empty() { format!("{kind}_{clean}") } else { String::new() }
}

/// 规范化维普记录号（排除纯日期字符串）。
fn normalize_cqvip_id(bare: &str) -> String {
    let valid_chars = bare.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    let is_date = bare.len() == 10 && bare.as_bytes()[4] == b'-' && bare.as_bytes()[7] == b'-';
    if !bare.is_empty() && bare.len() <= 200 && valid_chars && !is_date {
        bare.to_string()
    } else {
        String::new()
    }
}

/// 规范原生号中的百分号编码，避免将原生号解释成文件路径。
fn normalize_opaque_token(token: &str) -> String {
    if token.is_empty() || token.len() > 500 { return String::new(); }
    let mut bytes = Vec::with_capacity(token.len());
    let mut iter = token.bytes();
    while let Some(b) = iter.next() {
        if b == b'%' {
            let Some(a) = iter.next().and_then(|b| (b as char).to_digit(16)) else { return String::new() };
            let Some(b) = iter.next().and_then(|b| (b as char).to_digit(16)) else { return String::new() };
            bytes.push((a * 16 + b) as u8);
        } else { bytes.push(b); }
    }
    let Ok(decoded) = String::from_utf8(bytes) else { return String::new() };
    if decoded.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\')
        || decoded.split('/').any(|part| part.is_empty() || matches!(part, "." | "..")) { return String::new(); }
    let mut out = String::new();
    for b in decoded.bytes() {
        if b.is_ascii_alphanumeric() || b"._~+=-".contains(&b) { out.push(b as char); }
        else { out.push_str(&format!("%{b:02X}")); }
    }
    if out.len() <= 500 { out } else { String::new() }
}

/// 生成规范化标题去重键：小写，非字母数字折叠为空格，去首尾空白。
pub fn normalize_title_key(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut prev_space = true;
    for ch in title.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

/// 将 OpenAlex 的 `abstract_inverted_index` 重组为连续正文。
pub fn abstract_from_inverted_index(index: &HashMap<String, Vec<usize>>) -> String {
    let mut ordered: BTreeMap<usize, &str> = BTreeMap::new();
    for (word, positions) in index {
        for &pos in positions {
            if pos <= 20_000 {
                ordered.insert(pos, word.as_str());
            }
        }
    }
    ordered.values().copied().collect::<Vec<_>>().join(" ")
}

/// 去除 Crossref JATS XML/HTML 标签并解码常见实体。
pub fn strip_jats_html(raw: &str) -> String {
    let mut plain = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => {
                in_tag = true;
                plain.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => plain.push(ch),
            _ => {}
        }
    }
    let decoded = plain
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#039;", "'")
        .replace("&amp;", "&");
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 提取文献记录应写入 `ext_ids` 的规范化外部标识集合。
pub fn ext_ids_for_work(work: &ResearchWork) -> Vec<ExtId> {
    let mut out = Vec::new();
    let oa = openalex_work_id(&work.id);
    if !oa.is_empty() {
        out.push(ExtId { kind: "openalex".to_string(), value: oa });
    }
    let doi = normalize_doi(&work.doi);
    if !doi.is_empty() {
        out.push(ExtId { kind: "doi".to_string(), value: doi });
    }
    if !work.page_url.trim().is_empty() {
        out.push(ExtId { kind: "url".to_string(), value: work.page_url.trim().to_string() });
    }
    for ext in &work.extra_ids {
        let kind = ext.kind.trim().to_ascii_lowercase();
        let value = normalize_ext_value(&kind, &ext.value);
        if !kind.is_empty() && !value.is_empty() {
            let item = ExtId { kind, value };
            if !out.contains(&item) {
                out.push(item);
            }
        }
    }
    out
}

/// 按外部标识种类归一化值。
pub fn normalize_ext_value(kind: &str, value: &str) -> String {
    match kind {
        "doi" => normalize_doi(value),
        "openalex" => openalex_work_id(value),
        "pmcid" => {
            let id = value.trim().to_ascii_uppercase();
            if id.strip_prefix("PMC").is_some_and(|number| !number.is_empty() && number.len() <= 12
                && number.bytes().all(|b| b.is_ascii_digit()) && number.bytes().any(|b| b != b'0')) { id }
            else { String::new() }
        }
        "cnki" | "wanfang" | "cqvip" | "pubscholar" => normalize_chinese_id(kind, value),
        _ => value.trim().to_string(),
    }
}

/// 大小写无关前缀剥离辅助函数（使用 UTF-8 边界安全切片，避免多字节中文输入 panic）。
fn strip_prefix_ci<'a>(input: &'a str, prefix: &str) -> Option<&'a str> {
    let head = input.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        input.get(prefix.len()..)
    } else {
        None
    }
}
