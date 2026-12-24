//! 从真实字框恢复可检索的公式和表格。仅改变调研正文，不参与选区坐标和页面绘制。
#[path = "research_math.rs"]
mod math;
#[path = "research_tables.rs"]
mod tables;
#[path = "research_native.rs"]
mod native;

use crate::RawTextLine;
pub(crate) use native::page as native_page;

const MAX_GLYPHS: usize = 50_000;

/// 坐标为页面左上角起算的物理点，y 为基线。
#[derive(Clone,Copy)]
struct Glyph {
    ch: char,
    left:f32,
    right:f32,
    y:f32,
    size:f32,
    space:bool,
}

/// 同一位置的文字、脚标或一组已经确认的公式。
#[derive(Clone,Debug)]
struct Span {
    text:String,
    left:f32,
    right:f32,
    y:f32,
    size:f32,
    space:bool,
}

/// 只有真实水平线才参与分式判定。
#[derive(Clone,Copy)]
struct Rule { left:f32, right:f32, y:f32 }

impl Span {
    /// 新字框保留显式空格及实际宽度。
    fn start(g: Glyph) -> Self {
        Self { text:g.ch.into(), left:g.left, right:g.right, y:g.y, size:g.size, space:g.space }
    }
    /// 仅连接同一基线、字号相近且紧邻的连续字符。
    fn adjacent(&self,g:Glyph)->bool {
        let scale=self.size.min(g.size);
        !g.space && (self.size-g.size).abs()<scale*0.13 && g.left-self.right<=scale*0.13
            && g.left>=self.left && !large_symbol(g.ch) && !self.text.ends_with(large_symbol)
    }
    /// 水平中点用于对齐列和求和上下限。
    fn mid(&self) -> f32 { (self.left+self.right)*0.5 }
}

/// 上下限独立的大运算符单独保留。
fn large_symbol(c:char)->bool { matches!(c,'∑'|'∏'|'∫'|'∐'|'∮'|'⋂'|'⋃') }

/// 同基线相邻字形合为短词，保留非连续位置。
fn words(chars:&mut [Glyph])->Vec<Span> {
    chars.sort_by(|a,b|a.y.total_cmp(&b.y));
    let mut spans: Vec<Span> = Vec::new();
    let mut i=0;
    while i < chars.len() {
        let first = chars[i];
        let tolerance=(first.size*0.075).clamp(0.35,1.1);
        let n=chars[i..].partition_point(|g| g.y-first.y<=tolerance);
        let row=&mut chars[i..i+n];
        row.sort_by(|a,b|a.left.total_cmp(&b.left));
        let start=spans.len();
        // 连字的多个 Unicode 字符可共享同一字框。
        for g in row.iter().copied() {
            if spans.len()>start && let Some(prev)=spans.last_mut() && prev.adjacent(g) {
                prev.text.push(g.ch);
                prev.right=prev.right.max(g.right);
            } else { spans.push(Span::start(Glyph{y:first.y,..g})); }
        }
        i+=n;
    }
    spans
}

/// 原文的显式空格优先，弥补字体定位留下的词间空白。
fn append(out:&mut String,prev:Option<&Span>,cur:&Span) {
    if let Some(prev)=prev {
        let gap=cur.left-prev.right;
        let scale=cur.size.min(prev.size);
        if cur.space || gap>0.15*scale { out.push(' '); }
    }
    out.push_str(&cur.text);
}

/// 组合已按横坐标排序的词。
fn phrase<'a>(parts:impl Iterator<Item=&'a Span>)->String {
    let mut s=String::new();
    let mut last=None;
    for part in parts {
        append(&mut s,last,part);
        last=Some(part);
    }
    s
}

/// 先处理公式局部几何，再按行列组织表格和正文。
fn compose(mut glyphs:Vec<Glyph>, rules:&[Rule])->String {
    let mut spans = words(&mut glyphs);
    math::structure(&mut spans,rules);
    tables::render(spans)
}

/// 简易后端及离线测试用逐字四边形，不修改原始字框。
pub fn research_page_text(lines:&[RawTextLine])->String {
    let raw=|| lines.iter().map(|l|l.text.as_str()).collect::<Vec<_>>().join("\n");
    if lines.iter().map(|l|l.sizes.len()).sum::<usize>()>MAX_GLYPHS {return raw();}
    let mut glyphs=Vec::new();
    for line in lines {
        let mut space=false;
        if line.text.chars().count()!=line.sizes.len() || line.quads.len()!=line.sizes.len()*8 { return raw(); }
        for ((ch,q),&size) in line.text.chars().zip(line.quads.as_chunks::<8>().0).zip(&line.sizes) {
            if ch.is_whitespace() { space=true;continue; }
            if !size.is_finite() || size<=0. || !q.iter().all(|v|v.is_finite()) {return raw();}
            let y=q[5].max(q[7]);
            glyphs.push(Glyph {ch,left:q[0],right:q[2],y,size,space});
            space=false;
        }
    }
    let out=compose(glyphs,&[]);
    if out.trim().is_empty() {raw()} else {out}
}
