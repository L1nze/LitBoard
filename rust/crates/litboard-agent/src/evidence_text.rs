//! 按原句词面重合、否定和方向判断候选证据，保留原始引文与来源。题名和网页片段不能单独证明论点。

use litboard_research::ResearchWork;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const STOP: &str = " the a an and or of to in on for with from by as at this that these those we our their its it is are was were be been being has have had using used study studies paper results result method methods show shows shown ";

/// 拆解英文实词及中文双字词，保留标识中的数字。
pub(super) fn terms(text: &str) -> BTreeSet<String> {
    let mut result = BTreeSet::new();
    let mut previous = None;
    let mut latin = String::new();
    for c in text.chars().flat_map(char::to_lowercase).chain([' ']) {
        let cjk = ('\u{3400}'..='\u{9fff}').contains(&c);
        if !cjk && c.is_alphanumeric() {
            latin.push(c);
        } else if !latin.is_empty() {
            if !STOP.contains(&format!(" {latin} ")) { result.insert(std::mem::take(&mut latin)); }
            latin.clear();
        }
        if cjk && let Some(before) = previous { result.insert(format!("{before}{c}")); }
        previous = cjk.then_some(c);
    }
    result
}

/// 只在句界分割，保留原文中的标点和小数。
pub(super) fn sentences(text: &str) -> Vec<&str> {
    let mut result = Vec::new();
    let mut start = 0;
    for (index, ch) in text.char_indices() {
        let end = index + ch.len_utf8();
        if matches!(ch, '\r'|'\n'|'。'|'？'|'！'|'；'|';')
            || (matches!(ch, '.'|'?'|'!') && text[end..].starts_with(char::is_whitespace))
        {
            let part = text[start..end].trim();
            if !part.is_empty() { result.push(part); }
            start = end;
        }
    }
    let last = text[start..].trim();
    if !last.is_empty() { result.push(last); }
    result
}

/// 检测表达比较、推断和否定的中英文词。
fn signals(text: &str, english: &[&str], chinese: &[&str]) -> bool {
    chinese.iter().any(|s| text.contains(s))
        || text.split(|c: char| !c.is_ascii_alphabetic() && c != '\'')
            .any(|word| english.iter().any(|w| match w.strip_suffix('*') {
                Some(stem) => word.starts_with(stem),
                None => word == *w,
            }))
}

/// 检测双向变化时保持保守。
fn direction(text: &str) -> (bool, bool) {
    (signals(text, &["increas*", "improv*", "enhanc*", "rais*", "higher", "boost*"], &["提高","提升","增加","增强","升高"]),
     signals(text, &["decreas*", "reduc*", "lower*", "inhibit*", "suppress*", "worsen*"], &["降低","减少","下降","抑制","恶化"]))
}

/// 区分否定与无显著变化。
fn negative(text: &str) -> bool {
    signals(text, &["not","no","never","without","cannot","can't","unable","lack*","fail*","insignificant"],
        &["不","没有","未","无法","无显著"])
}

/// 不将猜测、假设或研究目的当成结论。
fn uncertain(text: &str) -> bool {
    signals(text, &["may","might","could","possibly","potential*","hypothes*","whether","aim*","investigat*",
        "examin*","evaluat*","test*","if","future","suggest*","refut*","disprov*","reject*","question*"],
        &["可能","假设","是否","旨在","有待","？","?"])
}

/// 逐词匹配，避免将单词的一部分解释为完整论点。
fn normal(value: &str) -> String {
    let text = value.split(|c:char| !c.is_alphanumeric()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    format!(" {text} ")
}

/// 完整摘要原句须明确包含论点并符合其方向。
fn assess(claim: &str, sentence: &str, abstract_sentence: bool, count: usize) -> (u8, bool) {
    let (claim, sentence) = (claim.to_lowercase(), sentence.to_lowercase());
    let (expected, seen) = (direction(&claim), direction(&sentence));
    let opposite = expected.0 != expected.1 && expected == (seen.1, seen.0);
    let mismatch = opposite || negative(&claim) != negative(&sentence);
    let relation = expected.0 || expected.1 || signals(&claim,
        &["caus*","associat*","correlat*","predict*","detect*","prevent*","lead","leads","enable*","require*"],
        &["导致","相关","预测","防止","检测"]);
    let strong = abstract_sentence && count >= 3 && relation && sentence.chars().count() <= 600
        && !mismatch && seen == expected && seen != (true,true) && !uncertain(&sentence)
        && normal(&sentence).contains(&normal(&claim));
    (if strong { 2 } else { 1 }, mismatch)
}

#[derive(Default)]
pub(super) struct Evidence {
    pub rank: (u8, usize),
    pub data: Value,
}

/// 遍历候选真实文本并保留得分最高的原句。
pub(super) fn evaluate(variants: &[String], work: &ResearchWork) -> Evidence {
    let mut best = Evidence { rank: (0,0), data: json!({
        "source":"none", "verdict":"none","text":"","provider":null,"polarityMismatch":false
    }) };
    let providers = &work.evidence_providers;
    for (name, text, provider) in [
        ("abstract",&work.abstract_text,providers.abstract_provider.as_deref()),
        ("snippet",&work.snippet,providers.snippet_provider.as_deref()),
        ("title",&work.title,None),
    ] {
        if text.is_empty() { continue; }
        let input: String = text.chars().take(12000).collect();
        let parts = sentences(&input);
        for claim in variants {
            let words = terms(claim);
            if words.is_empty() { continue; }
            for (i,line) in parts.iter().enumerate() {
                let complete = text.len() == input.len() || i+1 < parts.len();
                let shared = words.intersection(&terms(line)).count();
                let coverage = shared * 100 / words.len();
                if coverage < 40 { continue; }
                let (score, mismatch) = assess(claim, line, name == "abstract" && complete, words.len());
                let rank = (if name == "title" { 0 } else { score }, coverage);
                if rank <= best.rank { continue; }
                best = quote(rank, line, name, provider, mismatch, claim != &variants[0]);
            }
        }
    }
    best
}

/// 输出原句节选，不添加不属于原文的省略符号。
fn quote(rank: (u8,usize), line: &str, source: &str, provider: Option<&str>, mismatch: bool, translated: bool) -> Evidence {
    let verdict = ["none","partial","supports"][rank.0 as usize];
    let shown: String = line.chars().take(600).collect();
    let omitted = line.chars().count().saturating_sub(600);
    Evidence { rank, data: json!({
        "source":source,"verdict":verdict,"provider":provider,"text":shown,
        "coverage":rank.1 as f64/100.0,"polarityMismatch":mismatch,
        "matchedTranslation":translated,"textOmittedChars":omitted
    }) }
}
