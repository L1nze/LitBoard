//! 结合字号、相对基线、数学语境和可验证的分数线恢复公式。歧义片段保留原字。
use super::{Rule,Span,large_symbol,phrase};
use std::collections::BTreeMap;

/// 先收上下标和大算符限位，再识别堆叠分数。
pub(super) fn structure(parts:&mut Vec<Span>, rules:&[Rule]) {
    attach_scripts(parts);
    parts.retain(|s|!s.text.is_empty());
    if rules.is_empty() {return;}
    let mut combined=Vec::new();
    for &rule in rules.iter().take(512) {
        if let Some(fraction)=fraction(parts,rule) { combined.push(fraction); }
    }
    if !combined.is_empty() {
        parts.retain(|s|!s.text.is_empty());
        parts.extend(combined);
        parts.sort_by(|a,b|a.y.total_cmp(&b.y).then(a.left.total_cmp(&b.left)));
    }
}

/// 按纵向范围二分，避免逐字两两比较。
fn nearby(parts:&[Span], y:f32, distance:f32) -> std::ops::Range<usize> {
    let begin=parts.partition_point(|p|p.y<y-distance);
    let end=parts.partition_point(|p|p.y<=y+distance);
    begin..end
}

/// 给紧邻的小字找同一公式内字号更大的基准词。
fn attachment(base:&Span, script:&Span) -> Option<f32> {
    let ratio=script.size/base.size;
    if !(0.43..=0.91).contains(&ratio) {return None;}
    let dy=(script.y-base.y)/base.size;
    let dx=(script.left-base.right)/base.size;
    if matches!(script.text.as_str(),"◦"|"°") && base.text.ends_with(|c:char| c.is_ascii_digit())
        && (-0.8..-0.15).contains(&dy) && (-0.1..0.65).contains(&dx) { return Some(dx.abs()); }
    let offset=(script.mid()-base.mid()).abs()/base.size;
    if base.text.starts_with(large_symbol) && offset < 0.65 && (0.42..1.62).contains(&dy.abs()) {
        return Some(offset*0.12);
    }
    if !(-0.24..0.36).contains(&dx) || !(0.105..=0.82).contains(&dy.abs()) {return None;}
    if base.text.ends_with(['=',',',':',';']) || script.text.contains(['|','\t']) {return None;}
    Some(dx.abs()+dy.abs()*0.28)
}

/// 公式语境只采用明确的数学运算符，避免把短标签当成变量关系。
fn math_operator(c:char)->bool {
    matches!(c,'='|'≈'|'+'|'−'|'≡'|'×'|'≤'|'≥'|'∝'|'≠')
}

/// 拉丁和希腊单字母是常见变量，普通词和单位需要额外证据。
fn variable(c:char)->bool {
    c.is_ascii_alphabetic() || matches!(c,'α'..='ω'|'Α'..='Ω')
}

/// 只从同一基线的紧邻文字获取等式或正文线索。
fn script_context(parts:&[Span],index:usize)->(bool,bool) {
    let base=&parts[index];
    let original=base.text.split(['_','^']).next().unwrap_or_default();
    let mut equation=original.contains(math_operator);
    let mut prose=original.split(math_operator).any(|word|word.chars()
        .filter(|c|c.is_alphabetic()).take(3).count()==3);
    for i in nearby(parts,base.y,base.size*0.095) {
        if i==index {continue;}
        let p=&parts[i];
        let gap=(base.left-p.right).max(p.left-base.right)/base.size;
        if !(-0.18..=1.3).contains(&gap) || p.size<base.size*0.85 {continue;}
        let word=p.text.split(['_','^']).next().unwrap_or_default();
        if word.contains(math_operator) {equation=true;}
        else if word.chars().filter(|c|c.is_alphabetic()).take(2).count()==2 {prose=true;}
    }
    (equation,prose)
}

/// 方括号、引文列表、纯数字范围等有歧义的脚标保留原文。
fn power_text(text:&str)->bool {
    let expression=text.trim_start_matches(['+','-','−']);
    let citation_range=expression.split_once(['-','−']).is_some_and(|(a,b)| {
        a.trim().chars().all(|c|c.is_ascii_digit()) && b.trim().chars().all(|c|c.is_ascii_digit())
    });
    !citation_range && text.chars().all(|c| variable(c) || c.is_ascii_digit()
        || matches!(c,'+'|'-'|'−'|'±'|'×'|'/'|'.'|' '))
}

/// 几何关系确认后，普通上标另需数学证据；上下限和下标仍沿用原流程。
fn script_allowed(parts:&[Span],index:usize,below:bool,script:&str)->bool {
    let base=&parts[index].text;
    if below || base.starts_with(large_symbol) {return true;}
    if matches!(script,"◦"|"°") && base.ends_with(|c:char|c.is_ascii_digit()) {
        return true;
    }
    let original=base.split(['_','^']).next().unwrap_or_default();
    let atom=original.rsplit(math_operator).next().unwrap_or_default().trim();
    let mut chars=atom.chars();
    let Some(first)=chars.next() else {return false;};
    let single=variable(first) && chars.as_str().is_empty();
    if !power_text(script) {return false;}
    if single && base.contains("_{") {return true;}
    let (equation,prose)=script_context(parts,index);
    let numeric=atom.chars().all(|c|c.is_ascii_digit() || c=='.');
    let compact=atom.chars().count()<=2 && atom.chars().all(|c|variable(c) || c.is_ascii_digit());
    // 孤立的大写标签也可能是表格分组；需要额外的等式证据。
    let isolated_variable=single && !first.is_uppercase();
    !prose && (isolated_variable || (equation && (numeric || compact)))
}

/// 只探测字号明显较小的局部片段。
fn attach_scripts(parts:&mut [Span]) {
    let largest=parts.iter().map(|p|p.size).fold(0.,f32::max);
    let mut groups:BTreeMap<usize,Vec<usize>>=BTreeMap::new();
    for (i,s) in parts.iter().enumerate() {
        if s.size>largest*0.91 || s.text.chars().count()>16 {continue;}
        let range=nearby(parts,s.y,(s.size*3.3).min(70.));
        if range.len()>512 {continue;}
        let best=range.filter_map(|j|attachment(&parts[j],s).map(|score|(score,j)))
            .min_by(|a,b|a.0.total_cmp(&b.0));
        if let Some((_,j))=best { groups.entry(j).or_default().push(i); }
    }
    let mut groups:Vec<_>=groups.into_iter().collect();
    groups.sort_by(|a,b|parts[a.0].size.total_cmp(&parts[b.0].size));
    for (index,ids) in groups { combine_scripts(parts,index,&ids); }
}

/// 同一主符号的上下标各自归组，避免串位。
fn combine_scripts(parts:&mut [Span], index:usize, ids:&[usize]) {
    let base=parts[index].y;
    for (below,mark) in [(true,'_'),(false,'^')] {
        let mut selected:Vec<_>=ids.iter().copied().filter(|&i|(parts[i].y>base)==below).collect();
        if selected.is_empty() {continue;}
        selected.sort_by(|&a,&b|parts[a].left.total_cmp(&parts[b].left));
        let first=&parts[selected[0]];
        if selected.iter().any(|&i|(parts[i].y-first.y).abs()>0.15*first.size) { continue; }
        let script=phrase(selected.iter().map(|&i|&parts[i]));
        if script.is_empty() || !script_allowed(parts,index,below,&script) {continue;}
        if mark=='^' && matches!(script.as_str(),"◦"|"°") && parts[index].text.ends_with(|c:char| c.is_ascii_digit()) {
            parts[index].text.push('°');
        } else { parts[index].text.push_str(&format!("{mark}{{{script}}}")); }
        for i in selected {
            parts[index].right=parts[index].right.max(parts[i].right);
            parts[i].text.clear();
        }
    }
}

/// 分数线两侧必须各只有一行、居中且有数学语境。
fn fraction(parts:&mut [Span],bar:Rule)->Option<Span> {
    let width=bar.right-bar.left;
    if !(2.0..=200.0).contains(&width) {return None;}
    let range=nearby(parts,bar.y,34.);
    if range.len()>512 {return None;}
    let inside=|p:&Span|p.left>=bar.left-1.4 && p.right<=bar.right+1.4 && !p.text.is_empty();
    let (top,bottom):(Vec<_>,Vec<_>)=range.clone().filter(|&j| {
        let p=&parts[j];
        inside(p) && ((p.y-bar.y)/p.size).abs()<1.33
    }).partition(|&j|parts[j].y<bar.y);
    if !centered(parts,&top,bar) || !centered(parts,&bottom,bar) {return None;}
    let size=parts[top[0]].size.max(parts[bottom[0]].size);
    let y=equation_baseline(parts,range,bar,size)?;
    let numerator=phrase(top.iter().map(|&j|&parts[j]));
    let denominator=phrase(bottom.iter().map(|&j|&parts[j]));
    for i in top.into_iter().chain(bottom) { parts[i].text.clear(); }
    Some(Span {text:format!("({numerator})/({denominator})"),left:bar.left,right:bar.right,y,size,space:false})
}

/// 排除整行表格横线或横跨两栏的装饰线。
fn centered(parts:&[Span], ids:&[usize], bar:Rule)->bool {
    let Some(&first)=ids.first() else {return false;};
    let a=&parts[first];
    let b=&parts[*ids.last().expect("nonempty")];
    let diff=((a.left+b.right)-(bar.left+bar.right)).abs()*0.5;
    ids.len()<=20 && diff<=a.size*0.48 && (a.y-b.y).abs()<=a.size*0.08
        && ids.windows(2).all(|p|parts[p[1]].left-parts[p[0]].right<a.size)
}

/// 邻近等式定位分数基线，缺少可信证据时原样保留。
fn equation_baseline(parts:&[Span],range:std::ops::Range<usize>,bar:Rule,size:f32)->Option<f32>{
    for i in range {
        let p=&parts[i];
        let shift=(p.y-bar.y)/size;
        let gap=(bar.left-p.right).max(p.left-bar.right);
        if !(-0.03..0.68).contains(&shift) || !(-0.18..2.6).contains(&(gap/size)) {continue;}
        let text=p.text.trim();
        let left_relation=p.right<=bar.left+size*0.18 && text.ends_with(math_operator);
        let right_relation=p.left>=bar.right-size*0.18 && text.starts_with(math_operator);
        if left_relation || right_relation {return Some(p.y);}
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造合成词框，直接验证公式处理前后的字符归属。
    fn span(text: &str, left: f32, y: f32, size: f32) -> Span {
        Span {text: text.into(), left, right: left + size * 0.5 * text.chars().count() as f32,
            y, size, space:false}
    }

    /// 数据表下划线旁的短标签不能作为分式的充分证据。
    #[test]
    fn table_underline_stays_linear() {
        for label in ["n", "n=12"] {
            let mut parts = vec![span("Group A",20.,52.,10.), span(label,60.,61.,10.),
                span("Group B",20.,68.,10.)];
            structure(&mut parts, &[Rule {left:18., right:57., y:60.}]);
            assert_eq!(parts.iter().map(|p|p.text.as_str()).collect::<Vec<_>>(),
                ["Group A", label, "Group B"]);
        }
    }

    /// 等式旁真实的横线与堆叠词恢复为分式。
    #[test]
    fn fraction_preserves_equation() {
        let mut parts = vec![span("Q",25.,52.,10.),span("C =",3.,63.,10.),
            span("V",25.,69.,10.)];
        structure(&mut parts, &[Rule {left:21.,right:34.,y:60.}]);
        assert_eq!(parts.iter().map(|p|p.text.as_str()).collect::<Vec<_>>(),
            ["C =", "(Q)/(V)"]);
    }
}
