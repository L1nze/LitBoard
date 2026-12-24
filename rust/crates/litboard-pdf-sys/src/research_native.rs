//! PDFium 的快速文字入口。普通页面直接批量读取，疑似公式或表格才读取字符位置与细线。
use super::{Glyph, MAX_GLYPHS, Rule, compose};
use crate::{PdfSysError, pdfium_extract::map_pdfium_err};
use pdfium_render::prelude::*;

/// 只对可能含结构化内容的页面支付逐字跨库开销。
pub(crate) fn page(page:&PdfPage<'_>)->Result<String,PdfSysError> {
    let text=page.text().map_err(map_pdfium_err)?;
    let plain=plain_text(&text.all());
    let mut rules=None;
    if !needs_layout(&plain) {
        if !two_short_lines(&plain) { return Ok(plain); }
        let lines=horizontal_rules(page,page.height().value);
        if lines.is_empty() {return Ok(plain);}
        rules=Some(lines);
    }
    let (width,height)=(page.width().value,page.height().value);
    let Some(symbols)=visible_glyphs(&text,width,height) else {return Ok(plain);};
    Ok(compose(symbols,&rules.unwrap_or_else(||horizontal_rules(page,height))))
}

/// 去掉 PDFium 的软换行占位符，保持普通连字符和页内偏移。
fn plain_text(text:&str)->String {
    let mut value=text.lines().map(str::trim_end).filter(|s|!s.is_empty()).collect::<Vec<_>>().join("\n");
    value.retain(|c|matches!(c,'\t'|'\n') || !c.is_control() && !matches!(c,'\u{ad}'|'\u{fffe}'));
    value
}

/// 任意字框不可信时整页回退，不能只删掉定位失败的正文。
fn visible_glyphs(text:&PdfPageText<'_>,width:f32,height:f32)->Option<Vec<Glyph>> {
    let chars=text.chars();
    let count=chars.len();
    if count>MAX_GLYPHS || count==0 {return None;}
    let mut symbols=Vec::with_capacity(count);
    let mut spaced=false;
    for ch in chars.iter() {
        let Some(value)=ch.unicode_char() else {continue};
        if value.is_whitespace() {
            spaced=matches!(value,' '|'\t'|'\u{a0}');
            continue;
        }
        if value.is_control() && value!='\u{2}' {continue;}
        if symbols.is_empty() && ch.angle_degrees().is_ok_and(|a|a.abs()>8.0) {return None;}
        let letter=glyph(&ch,value,height,spaced)?;
        if letter.left>=width || letter.right<=0. || letter.y+letter.size<0. || letter.y-letter.size>height {
            return None;
        }
        symbols.push(letter);
        spaced=false;
    }
    (!symbols.is_empty()).then_some(symbols)
}

/// 排除文献引用序号，再判断是否需要逐字版面提取。
fn needs_layout(text:&str)->bool {
    let (mut short,mut numeric)=(0,0);
    for line in text.lines() {
        let (mut digits,mut len,mut words)=(0,0,0);
        let mut prev=' ';
        let mut citation=false;
        for c in line.chars() {
            len+=1;
            if c=='[' {citation=true;}
            if c==']' {citation=false;}
            if matches!(c,'='|'≤'|'≥'|'±'|'≈'|'∑'|'√'|'∫'|'×'|'−'|'∂'|'∞'|'∏'|'∝'|'∇'|'α'..='ω'|'Α'..='Ω') {return true;}
            if c.is_ascii_digit() && !prev.is_ascii_digit() && !citation {
                if prev.is_ascii_alphabetic() {return true;}
                digits+=1;
            }
            if prev.is_whitespace() && !c.is_whitespace() { words+=1; }
            prev=c;
        }
        if (1..=35).contains(&len) {short+=1;} else {short=0;}
        if digits>1 && words<=(digits+2)*2 {numeric+=1;}
        if short>=3 || numeric>=2 {return true;}
    }
    false
}

/// 短公式可能只有分子、横线与分母。
fn two_short_lines(text:&str)->bool {
    let mut lines=text.lines();
    let Some(a)=lines.next() else {return false;};
    let Some(b)=lines.next() else {return false;};
    lines.next().is_none() && a.chars().count()<=30 && b.chars().count()<=30
}

/// 缺少有效坐标则由调用方回退 PDFium 原文。
fn glyph(c:&PdfPageTextChar<'_>,ch:char,height:f32,space:bool)->Option<Glyph> {
    let bounds=c.loose_bounds().or_else(|_|c.tight_bounds()).ok()?;
    let left=bounds.left().value;
    let right=bounds.right().value;
    let size=c.scaled_font_size().value.abs();
    let y=height-c.origin_y().ok()?.value;
    if !size.is_finite() || !(0.01..=2000.).contains(&size) || !y.is_finite()
        || !left.is_finite() || !right.is_finite() {return None;}
    let ch=if matches!(ch,'\u{2}'|'\u{fffe}'|'\u{ad}') { '-' } else { ch };
    let mut g=Glyph{ch,left,right:right.max(left),y,size,space};
    if matches!(ch,'P'..='R'|'X'..='Z'|'H'|'I') && bounds.height().value>=size*0.9 {
        let font=c.font_name();
        if let Some(op)=tex_operator(&font,ch) {
            g.ch=op;
            g.y=height-(bounds.top().value+bounds.bottom().value)*0.5+size*0.25;
        }
    }
    Some(g)
}

/// 仅在确认 Computer Modern 扩展符号字体时修复缺失的 Unicode 映射。
fn tex_operator(font:&str,ch:char)->Option<char> {
    let name=font.rsplit('+').next()?.to_ascii_uppercase();
    let suffix=name.strip_prefix("CMEX")?;
    if !suffix.bytes().all(|c|c.is_ascii_digit()) { return None; }
    match ch {
        'P'|'X'=>Some('∑'), 'Q'|'Y'=>Some('∏'), 'R'|'Z'=>Some('∫'), 'H'|'I'=>Some('∮'), _=>None
    }
}

/// 限制路径扫描规模，不解析图片或复杂绘图。
fn horizontal_rules(page:&PdfPage<'_>,height:f32)->Vec<Rule> {
    let mut rules=Vec::new();
    for object in page.objects().iter().take(4096) {
        if object.as_path_object().is_none() {continue;}
        let Ok(b)=object.bounds() else {continue;};
        let left=b.left().value;
        let right=b.right().value;
        let thickness=(b.top().value-b.bottom().value).abs();
        if (2.0..=200.0).contains(&(right-left)) && thickness<=1.8 {
            rules.push(Rule{left,right,y:height-(b.top().value+b.bottom().value)*0.5});
        }
        if rules.len()>=512 {break;}
    }
    rules
}

/// 普通引用编号不触发逐字解析。
#[test]
fn numbered_citations_are_plain_prose() {
    let body="The first result follows earlier observations [1, 2].\nThe second result reproduces prior findings [3, 4].";
    assert!(!needs_layout(body));
    assert!(!two_short_lines(body));
    assert!(two_short_lines("numerator\ndenominator"));
}

/// 软换行标记不应进入检索、导出和 AI 正文。
#[test]
fn soft_break_does_not_split_a_word() {
    assert_eq!(plain_text("A cali\u{2}brated model  \r\nThermo-electric"), "A calibrated model\nThermo-electric");
}
