//! 参考 pdfplumber 的多行对齐及 Tabula 的列区间思路，保留缺值，防止双栏段落串行。
use super::{Span, append};
#[path = "research_columns.rs"]
mod columns;

struct Row {
    y: f32,
    em: f32,
    cells: Vec<Span>,
}

/// 先按基线分行，再用字号归一化的宽空白切分候选格。
fn rows(spans:Vec<Span>)->Vec<Row> {
    let mut lines=Vec::new();
    let mut iter=spans.into_iter().peekable();
    while let Some(first)=iter.next() {
        let (y,em)=(first.y,first.size);
        let mut baseline=vec![first];
        while iter.peek().is_some_and(|s|(s.y-y).abs()<em*0.09) {
            baseline.push(iter.next().expect("peeked"));
        }
        baseline.sort_by(|a,b|a.left.total_cmp(&b.left));
        let cells=split_cells(baseline);
        lines.push(Row { y, em, cells });
    }
    lines
}

/// 逐字保留单元格内的词间空格。
fn split_cells(spans:Vec<Span>)->Vec<Span> {
    let mut cells=Vec::new();
    let mut group=spans.into_iter().peekable();
    while let Some(mut cell)=group.next() {
        while group.peek().is_some_and(|s|s.left-cell.right<cell.size.max(s.size)*0.95) {
            let s=group.next().expect("peeked");
            let mut text=std::mem::take(&mut cell.text);
            append(&mut text,Some(&cell),&s);
            cell.text=text;
            cell.right=cell.right.max(s.right);
        }
        cells.push(cell);
    }
    cells
}

/// 行距突增或正文段落提示结构结束。
fn possible(row:&Row)->bool {
    (1..=32).contains(&row.cells.len()) && row.cells.iter().all(|c| {
        c.right-c.left<=row.em*25.0 && c.text.split_whitespace().count()<=6
            && !c.text.contains(['=','∑','∫'])
    })
}

/// 左齐、居中、右齐三者取误差最小的一种。
fn error(a:&Span,b:&Span)->f32 {
    (a.left-b.left).abs().min((a.right-b.right).abs()).min((a.mid()-b.mid()).abs())
}

/// 各格只能落在后方唯一列，缺失列必须保留。
fn aligned<'a>(row:&'a Row, template:&Row)->Option<Vec<&'a str>> {
    let mut columns=vec!["";template.cells.len()];
    let mut from=0;
    for (k,cell) in row.cells.iter().enumerate() {
        let end=columns.len().checked_sub(row.cells.len()-k-1)?;
        let (index,distance)=(from..end).map(|i|(i,error(cell,&template.cells[i])))
            .min_by(|a,b|a.1.total_cmp(&b.1))?;
        if distance>row.em.max(template.em)*0.62 { return None; }
        columns[index]=cell.text.trim();
        from=index+1;
    }
    Some(columns)
}

/// 数值格要求完整测量值，避免把数字开头的编号段落识别成数据。
fn data_cell(text: &str) -> bool {
    let text = text.trim().trim_start_matches(['+', '-', '−', '<', '>', '≤', '≥', '±', '(']);
    text.starts_with(|c: char| c.is_ascii_digit()) && text.chars().count() <= 20
        && text.chars().all(|c| c.is_ascii_digit() || matches!(c,
            '.' | ',' | ' ' | '+' | '-' | '−' | '±' | '%' | '‰' | '(' | ')' | 'e' | 'E' | '×' | '–'))
}

/// 表格的连续候选行必须满足格数、宽度和行距限制。
fn table_extent(rows: &[Row], limit: usize) -> usize {
    let mut n = 1;
    while n < rows.len().min(limit) && possible(&rows[n])
        && rows[n].y - rows[n - 1].y < rows[n].em.max(rows[n - 1].em) * 2.45 {
        n += 1;
    }
    n
}

/// 对齐到已确认的列，保留内部单格行，但孤立尾行作为后续正文处理。
fn table_rows(rows: &[Row], template: &Row) -> Option<(usize, String)> {
    let mut output = Vec::new();
    let mut numeric = 0;
    let mut last_complete = 0;
    let mut complete_numeric = 0;
    let mut full_rows = 0;
    let two_columns = template.cells.len() == 2;
    for row in rows {
        let Some(cells) = aligned(row, template) else { break; };
        let has_data = cells.iter().skip(1).any(|s| data_cell(s));
        if two_columns && !output.is_empty() && !has_data && cells[1].split_whitespace().count() > 2 {
            break;
        }
        numeric += usize::from(has_data);
        full_rows += usize::from(row.cells.len() == template.cells.len());
        output.push(cells.join("\t"));
        if row.cells.len() >= 2 {
            last_complete = output.len();
            complete_numeric = numeric;
        }
    }
    output.truncate(last_complete);
    if output.len() < 3 || (two_columns && complete_numeric < 2)
        || (!two_columns && full_rows < 2 && complete_numeric < 2) { return None; }
    Some((output.len(), output.join("\n")))
}

/// 识别连续多行、相同列锚点的表格，要求起始行已有列结构证据。
fn table(rows: &[Row]) -> Option<(usize, String)> {
    if rows.len() < 3 || rows[0].cells.len() < 2 || !possible(&rows[0]) {
        return None;
    }
    let seed = table_extent(rows, 6);
    if seed < 3 { return None; }
    let template = rows[..seed].iter().max_by_key(|r| r.cells.len())?;
    let second = rows[1..seed].iter().find(|r| r.cells.len() >= 2)?;
    if template.cells.len() == 2 {
        if ![&rows[0], second].iter().any(|r| data_cell(&r.cells[1].text)) { return None; }
    } else if rows[0].cells.len() < template.cells.len() && second.cells.len() < template.cells.len() {
        return None;
    }
    table_rows(&rows[..table_extent(rows, 200)], template)
}

/// 无稳定列结构时不猜测表头或缺失值。
pub(super) fn render(spans:Vec<Span>)->String {
    let all=rows(spans);
    let mut lines=Vec::new();
    let mut i=0;
    while i<all.len() {
        let tail=&all[i..];
        if let Some((n,text))=table(tail).or_else(||columns::paragraph_columns(tail)) {
            lines.push(text);
            i+=n;
        } else {
            let separator = columns::row_separator(&tail[0]);
            lines.push(tail[0].cells.iter().map(|c|c.text.as_str()).collect::<Vec<_>>().join(separator));
            i+=1;
        }
    }
    lines.join("\n")
}
