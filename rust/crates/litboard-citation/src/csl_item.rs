//! 将文献快照投影为只含题录数据的 CSL 条目。

use hayagriva::citationberg::{json::Item, taxonomy::Kind};
use litboard_model::{CreatorSnapshot, PaperSnapshot, normalize_date, parse_creator_name};
use serde_json::{Value, json};

/// 使用内部文献 ID，保留格式化使用的题录字段。
pub(super) fn item(paper: &PaperSnapshot) -> Result<Item, String> {
    let Value::Object(mut fields) = super::csl::csl_export(paper) else {
        return Err("CSL 条目无法转换为对象".into());
    };
    fields.retain(|_, val| val.as_str().is_none_or(|s| !s.trim().is_empty()));
    fields.insert("id".into(), json!(paper.id.as_str()));
    let ty = fields.get("type").filter(|ty| serde_json::from_value::<Kind>((*ty).clone()).is_ok());
    let kind = if paper.entry_type == "misc" && paper.original_type.trim().is_empty() {
        json!("document")
    } else {
        ty.cloned().unwrap_or_else(|| json!("document"))
    };
    let thesis = kind == "thesis";
    fields.insert("type".into(), kind);
    for role in ["author", "editor", "translator"] {
        fields.remove(role);
        let names = people(paper, role);
        if !names.is_empty() {
            fields.insert(role.into(), json!(names));
        }
    }
    set_dates(&mut fields, paper);
    set_publication(&mut fields, paper, thesis);
    serde_json::from_value(Value::Object(fields)).map_err(|e| format!("{}：CSL 条目无效：{e}", paper.id))
}

/// 区分硕博学位并兼容旧条目的学校字段。
fn set_publication(fields: &mut serde_json::Map<String, Value>, paper: &PaperSnapshot, thesis: bool) {
    let genre = if thesis {
        if fields.get("publisher") == fields.get("container-title") {
            fields.remove("container-title");
        }
        if !fields.contains_key("publisher") && let Some(venue) = fields.remove("container-title") {
            fields.insert("publisher".into(), venue);
        }
        let chinese = paper.language.eq_ignore_ascii_case("zh") || paper.language.to_ascii_lowercase().starts_with("zh-");
        match (paper.entry_type.as_str(), chinese) {
            ("phdthesis", true) => "博士学位论文",
            ("phdthesis", false) => "Doctoral dissertation",
            ("mastersthesis", true) => "硕士学位论文",
            ("mastersthesis", false) => "Master’s thesis",
            _ => paper.source_type.trim(),
        }
    } else if paper.entry_type == "misc" {
        paper.source_type.trim()
    } else {
        ""
    };
    if !genre.is_empty() {
        fields.insert("genre".into(), json!(genre));
    }
}

/// 仅使用处理器支持的合法单日期。
fn set_dates(fields: &mut serde_json::Map<String, Value>, paper: &PaperSnapshot) {
    let mut issued = normalize_date(&paper.date);
    if issued.is_empty() && let Some(year) = paper.year.filter(|y| (1..=9999).contains(y)) {
        issued = format!("{year:04}");
    }
    for (key, date) in [("issued", issued), ("accessed", normalize_date(&paper.access_date))] {
        fields.remove(key);
        let parts: Vec<_> = date.split('-').map_while(|part| part.parse::<u16>().ok()).collect();
        if !parts.is_empty() {
            fields.insert(key.into(), json!({"date-parts": [parts]}));
        }
    }
}

/// 优先保留结构化角色，兼容仅有作者串的快照。
fn people(paper: &PaperSnapshot, role: &str) -> Vec<Value> {
    let mut names: Vec<_> = paper.creators.iter().filter(|c| c.creator_type == role).filter_map(person).collect();
    if role == "author" && names.is_empty() {
        names.extend(paper.authors.iter().filter_map(|raw| {
            if is_east_asian_name(raw) {
                Some(json!({"literal": raw.trim()}))
            } else {
                parse_creator_name(raw).as_ref().and_then(person)
            }
        }));
    }
    names
}

/// 保留汉字姓名顺序和机构名，规范拉丁姓氏。
fn person(person: &CreatorSnapshot) -> Option<Value> {
    let family = person.family.trim();
    let given = person.given.trim();
    let name = person.name.trim();
    if !name.is_empty() {
        Some(json!({"literal": name}))
    } else if is_east_asian_name(family) && (given.is_empty() || is_east_asian_name(given)) {
        Some(json!({"literal": format!("{family}{given}")}))
    } else if !family.is_empty() {
        Some(json!({"family": normalize_family(family), "given": given}))
    } else if !given.is_empty() {
        Some(json!({"literal": given}))
    } else {
        None
    }
}

/// 只调整各词均为大写字母的姓氏片段。
fn normalize_family(family: &str) -> String {
    let mut result = String::new();
    let mut rest = family;
    while let Some(start) = rest.find(|c: char| c.is_ascii_alphabetic()) {
        result.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
        let word = &rest[..end];
        if word.bytes().all(|c| c.is_ascii_uppercase()) {
            let lower = word.to_ascii_lowercase();
            let particle = matches!(lower.as_str(), "van" | "von" | "vom" | "der" | "den" | "de" | "del" | "della" | "dos" | "la" | "le" | "ter" | "ten" | "zu");
            if !particle || family == word {
                result.push_str(&word[..1]);
                result.push_str(&lower[1..]);
            } else {
                result.push_str(&lower);
            }
        } else {
            result.push_str(word);
        }
        rest = &rest[end..];
    }
    result.push_str(rest);
    result
}

/// 识别自然顺序的中日韩姓名。
fn is_east_asian_name(text: &str) -> bool {
    !text.trim().is_empty() && text.trim().chars().all(|c| cjk(c) || matches!(c, '·' | '・' | ' '))
}

/// 识别中日韩字符及补充汉字。
pub(crate) fn cjk(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{323af}')
}
