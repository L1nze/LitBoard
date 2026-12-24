//! 按重复的垂直栏锚点恢复正文阅读顺序，允许基线不同及个别缺行。
use super::{Row, Span, table};

struct Columns {
    left: f32,
    right: f32,
}

/// 检查栏起点距离与无文字的水平分隔带。
fn separated(a: &Span, b: &Span) -> bool {
    let em = a.size.max(b.size);
    b.left - a.left >= 6. * em && b.left - a.right >= em
}

/// 在有限的相邻行中寻找明显分隔的两个栏起点。
fn anchors(rows: &[Row]) -> Option<Columns> {
    let first = rows.first()?.cells.first()?;
    let mut previous = &rows[0];
    for row in rows.iter().take(8) {
        if row.cells.len() > 2 || row.y - previous.y > previous.em.max(row.em) * 2.45 {
            break;
        }
        for cell in &row.cells {
            let (a, b) = if first.left < cell.left { (first, cell) } else { (cell, first) };
            if separated(a, b) {
                return Some(Columns { left: a.left, right: b.left });
            }
        }
        previous = row;
    }
    None
}

impl Columns {
    /// 允许段首缩进，跨栏文字或第三个锚点结束区段。
    fn split<'a>(&self, row: &'a Row) -> Option<(Option<&'a Span>, Option<&'a Span>)> {
        let tolerance = row.em * 2.1;
        let mut left = None;
        let mut right = None;
        for cell in &row.cells {
            if (cell.left - self.left).abs() <= tolerance && cell.right <= self.right - row.em
                && left.is_none() {
                left = Some(cell);
            } else if (cell.left - self.right).abs() <= tolerance && right.is_none() {
                right = Some(cell);
            } else {
                return None;
            }
        }
        Some((left, right))
    }
}

/// 用短句或正文长度提供语言证据，保留孤立标签的物理行序。
fn prose(text: &str) -> bool {
    text.chars().count() >= 26 || text.split_whitespace().count() >= 3
}

/// 未能确认连续栏时仍避免将明显隔开的两段正文拼成一行。
pub(super) fn row_separator(row: &Row) -> &'static str {
    if let [a, b] = row.cells.as_slice() && separated(a, b)
        && prose(&a.text) && prose(&b.text) {
        "\n"
    } else {
        " "
    }
}

/// 两栏至少各三行，证明失败时仅查看有限行，成功时一次消费连续区段。
pub(super) fn paragraph_columns(rows: &[Row]) -> Option<(usize, String)> {
    let columns = anchors(rows)?;
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut last_left = rows[0].y;
    let mut last_right = rows[0].y;
    let mut confirmed = false;
    let mut count = 0;
    for (i, row) in rows.iter().enumerate() {
        if i >= 10 && !confirmed { return None; }
        if row.y - last_left.max(last_right) > row.em * 2.45
            || row.y - last_left.min(last_right) > row.em * 3.1 { break; }
        let Some((a, b)) = columns.split(row) else { break; };
        if i > 0 && a.is_some() && b.is_some() && table(&rows[i..]).is_some() { break; }
        if let Some(cell) = a { left.push(cell.text.as_str()); last_left = row.y; }
        if let Some(cell) = b { right.push(cell.text.as_str()); last_right = row.y; }
        count += 1;
        if !confirmed && left.len() >= 3 && right.len() >= 3 {
            confirmed = left.iter().chain(&right).any(|text| prose(text));
        }
    }
    confirmed.then(|| (count, format!("{}\n{}", left.join("\n"), right.join("\n"))))
}
