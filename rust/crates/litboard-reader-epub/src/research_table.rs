//! HTML 表格按实际网格展开，跨行/列的延续位置以空单元格表示。

use super::{cell_text, tree::Element};

const MAX_COLUMNS: usize = 256;
const MAX_GRID_CELLS: usize = 131_072;

struct Row<'a> {
    element: &'a Element,
    group_end: usize,
}

/// 表格过宽、跨度冲突或过度膨胀时保留源单元格及跨度说明。
pub(super) fn table_text(table: &Element) -> Option<String> {
    let rows = collect_rows(table);
    let mut lines: Vec<String> = table
        .elements()
        .filter(|element| element.name == "caption")
        .map(cell_text)
        .filter(|text| !text.is_empty())
        .collect();
    if !rows.is_empty() {
        if let Some(grid) = grid(&rows) {
            lines.extend(grid);
        } else {
            lines.push("[表格跨度无法可靠展开，以下为原始单元格顺序]".into());
            lines.extend(rows.iter().map(raw_row));
        }
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// 收集表格行并记录所属行组的结束位置。
fn collect_rows(table: &Element) -> Vec<Row<'_>> {
    let mut rows = Vec::new();
    let mut start = 0;
    for child in table.elements() {
        match child.name.as_str() {
            "tr" => rows.push(Row { element: child, group_end: 0 }),
            "thead" | "tbody" | "tfoot" => {
                finish_group(&mut rows, start);
                start = rows.len();
                rows.extend(
                    child.elements().filter(|row| row.name == "tr").map(|element| Row { element, group_end: 0 }),
                );
                finish_group(&mut rows, start);
                start = rows.len();
            }
            _ => (),
        }
    }
    finish_group(&mut rows, start);
    rows
}

/// 为当前行组内各行标记共同结束位置。
fn finish_group(rows: &mut [Row<'_>], start: usize) {
    let end = rows.len();
    for row in &mut rows[start..] {
        row.group_end = end;
    }
}

/// 遍历一行内的表头及数据单元格。
fn cells<'a>(row: &'a Row<'a>) -> impl Iterator<Item = &'a Element> {
    row.element.elements().filter(|cell| matches!(cell.name.as_str(), "th" | "td"))
}

/// 解析单元格跨度，处理缺省、非法及溢出值。
fn span(cell: &Element, name: &str) -> Option<usize> {
    let Some(raw) = cell.attr(name) else { return Some(1) };
    let raw = raw.trim();
    if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(raw.parse().unwrap_or(usize::MAX))
}

/// 在网格容量限制内展开表格并以制表符对齐。
fn grid(rows: &[Row<'_>]) -> Option<Vec<String>> {
    let actual_count = rows.iter().map(|row| cells(row).count()).sum::<usize>();
    let budget = MAX_GRID_CELLS.min(actual_count.saturating_mul(16).saturating_add(256));
    let mut active = [0; MAX_COLUMNS];
    let mut matrix = Vec::new();
    let mut width = 0;
    for (index, row) in rows.iter().enumerate() {
        let values = expand_row(row, index, &mut active)?;
        width = width.max(values.len());
        if width.max(1).saturating_mul(rows.len()) > budget {
            return None;
        }
        matrix.push(values);
    }
    Some(
        matrix
            .into_iter()
            .map(|mut row| {
                row.resize_with(width, String::new);
                row.join("\t")
            })
            .collect(),
    )
}

/// 按行列跨度展开单行，检测冲突并填充空位。
fn expand_row(row: &Row<'_>, index: usize, active: &mut [usize; MAX_COLUMNS]) -> Option<Vec<String>> {
    let mut values = Vec::new();
    let mut cursor = 0;
    for cell in cells(row) {
        while cursor < MAX_COLUMNS && active[cursor] > index {
            cursor += 1;
        }
        let columns = span(cell, "colspan")?.max(1);
        let end = cursor.checked_add(columns)?;
        if end > MAX_COLUMNS || active[cursor..end].iter().any(|until| *until > index) {
            return None;
        }
        let rowspan = span(cell, "rowspan")?;
        let until = if rowspan == 0 { row.group_end } else { index.saturating_add(rowspan).min(row.group_end) };
        active[cursor..end].fill(until);
        values.resize_with(end, String::new);
        values[cursor] = cell_text(cell);
        cursor = end;
    }
    let occupied = active.iter().rposition(|until| *until > index).map_or(0, |last| last + 1);
    values.resize_with(values.len().max(occupied), String::new);
    Some(values)
}

/// 按原单元格顺序输出文字及无法展开的跨度说明。
fn raw_row(row: &Row<'_>) -> String {
    cells(row)
        .map(|cell| {
            let mut output = String::new();
            for key in ["rowspan", "colspan"] {
                if let Some(value) = cell.attr(key).filter(|value| *value != "1") {
                    // 无效属性也保留原值，但不能生成额外的 TSV 行列。
                    let value = value.replace(['\t', '\r', '\n'], " ");
                    output.push_str(&format!("[{key}={value}] "));
                }
            }
            output.push_str(&cell_text(cell));
            output
        })
        .collect::<Vec<_>>()
        .join("\t")
}
