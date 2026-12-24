//! Word 表格和行内格式，共用笔记的 Markdown 单元格解析。

use super::{NoteDocx, format, text};
use litboard_ui::{is_table_line, is_table_sep, split_table_cells};

impl NoteDocx<'_> {
    /// 读取连续管道表格并生成原生 Word 表格。
    pub(super) fn table(&mut self, lines: &mut std::iter::Peekable<std::str::Lines<'_>>, first: &str) -> bool {
        if !is_table_line(first) || !lines.peek().is_some_and(|l| is_table_sep(l.trim())) { return false; }
        lines.next();
        let mut rows = vec![split_table_cells(first)];
        while let Some(line) = lines.next_if(|l| is_table_line(l.trim())) {
            rows.push(split_table_cells(line.trim()));
        }
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        self.xml("<w:tbl><w:tblPr><w:tblBorders><w:insideH w:val=\"single\"/><w:insideV w:val=\"single\"/></w:tblBorders></w:tblPr><w:tblGrid>".into());
        self.xml("<w:gridCol/>".repeat(width));
        self.xml("</w:tblGrid>".into());
        for (idx, mut row) in rows.into_iter().enumerate() {
            row.resize(width, String::new());
            self.xml("<w:tr>".into());
            for cell in row {
                self.xml("<w:tc>".into());
                if idx == 0 { self.xml(format::heading(&cell, 22)); }
                else { self.inline_paragraph(&cell); }
                self.xml("</w:tc>".into());
            }
            self.xml("</w:tr>".into());
        }
        self.xml("</w:tbl>".into());
        true
    }

    /// 处理加粗、斜体、删除线和代码。
    pub(super) fn styled_text(&mut self, mut line: &str) {
        while let Some(index) = line.find(['*', '~', '`']) {
            let (before, tail) = line.split_at(index);
            self.xml(format::text_run(before));
            if let Some((body, end, props)) = text::style(tail) {
                self.xml(format::styled_run(body, props));
                line = end;
            } else {
                self.xml(format::text_run(&tail[..1]));
                line = &tail[1..];
            }
        }
        self.xml(format::text_run(line));
    }
}
