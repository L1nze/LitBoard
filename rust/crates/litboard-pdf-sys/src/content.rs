//! PDF 内容流文本提取器：解析 BT/ET 文本算子并生成严格对齐的逐字 quad。

use crate::dict::{decode_hex_string, decode_literal_string};
use crate::types::RawTextLine;

/// 文本状态机上下文。
struct TextState {
    font: String,
    font_size: f64,
    x: f64,
    y: f64,
    leading: f64,
    page_height: f64,
}

/// 内容流词法记号。
#[derive(Debug, Clone)]
enum Token {
    Number(f64),
    Name(String),
    Text(String),
    Array(Vec<Token>),
    Op(String),
}

/// 从单页内容流中提取所有非空视觉行及逐字 quad。
pub(crate) fn extract_page_lines(stream: &[u8], bounds: [f64; 4]) -> Vec<RawTextLine> {
    let tokens = tokenize(&String::from_utf8_lossy(stream));
    let mut state = TextState {
        font: "F1".to_owned(),
        font_size: 12.0,
        x: 72.0,
        y: bounds[3] - 72.0,
        leading: 14.0,
        page_height: (bounds[3] - bounds[1]).max(1.0),
    };
    let mut operands: Vec<Token> = Vec::new();
    let mut lines: Vec<RawTextLine> = Vec::new();
    let mut in_text = false;

    for tok in tokens {
        match tok {
            Token::Op(op) => {
                handle_operator(&op, &operands, &mut state, &mut in_text, &mut lines);
                operands.clear();
            }
            other => operands.push(other),
        }
    }
    lines
}

/// 执行单个 PDF 文本绘制算子。
fn handle_operator(
    op: &str,
    ops: &[Token],
    st: &mut TextState,
    in_text: &mut bool,
    lines: &mut Vec<RawTextLine>,
) {
    match op {
        "BT" => *in_text = true,
        "ET" => *in_text = false,
        "Tf" if *in_text && ops.len() >= 2 => apply_tf(ops, st),
        "Tm" if *in_text && ops.len() >= 6 => apply_tm(ops, st),
        "Td" | "TD" if *in_text && ops.len() >= 2 => apply_td(op, ops, st),
        "TL" if *in_text && !ops.is_empty() => {
            if let Some(v) = as_num(&ops[ops.len() - 1]) {
                st.leading = v;
            }
        }
        "T*" if *in_text => st.y -= st.leading,
        "Tj" | "'" if *in_text => {
            if op == "'" {
                st.y -= st.leading;
            }
            if let Some(Token::Text(text)) = ops.last() {
                push_text_run(st, text, lines);
            }
        }
        "TJ" if *in_text => {
            if let Some(Token::Array(arr)) = ops.last() {
                let joined = join_tj_array(arr);
                push_text_run(st, &joined, lines);
            }
        }
        _ => {}
    }
}

/// 应用 `Tf` 字体与字号算子。
fn apply_tf(ops: &[Token], st: &mut TextState) {
    if let Token::Name(name) = &ops[ops.len() - 2] {
        st.font = name.clone();
    }
    if let Some(size) = as_num(&ops[ops.len() - 1]) {
        st.font_size = size.abs().max(1.0);
    }
}

/// 应用 `Tm` 绝对文本矩阵。
fn apply_tm(ops: &[Token], st: &mut TextState) {
    let base = ops.len() - 6;
    if let (Some(tx), Some(ty)) = (as_num(&ops[base + 4]), as_num(&ops[base + 5])) {
        st.x = tx;
        st.y = ty;
    }
}

/// 应用 `Td`/`TD` 相对位移算子。
fn apply_td(op: &str, ops: &[Token], st: &mut TextState) {
    let base = ops.len() - 2;
    if let (Some(dx), Some(dy)) = (as_num(&ops[base]), as_num(&ops[base + 1])) {
        st.x += dx;
        st.y += dy;
        if op == "TD" {
            st.leading = -dy;
        }
    }
}

/// 合并 `TJ` 数组中的文本片段。
fn join_tj_array(items: &[Token]) -> String {
    let mut out = String::new();
    for item in items {
        match item {
            Token::Text(s) => out.push_str(s),
            Token::Number(n) if *n < -180.0 => out.push(' '),
            _ => {}
        }
    }
    out
}

/// 为文本片段构建 `RawTextLine`，严格保证每字符 8 个 quad 浮点。
fn push_text_run(st: &mut TextState, text: &str, lines: &mut Vec<RawTextLine>) {
    if text.trim().is_empty() {
        return;
    }
    let size = st.font_size.max(1.0);
    let mu_top = (st.page_height - st.y - size).max(0.0);
    let mu_bottom = (st.page_height - st.y).max(mu_top + 1.0);
    let mut cursor_x = st.x;
    let start_x = cursor_x;
    let mut quads = Vec::with_capacity(text.chars().count() * 8);
    let mut sizes = Vec::with_capacity(text.chars().count());

    for ch in text.chars() {
        let advance = char_advance(ch, size);
        let x0 = cursor_x as f32;
        let x1 = (cursor_x + advance) as f32;
        let y0 = mu_top as f32;
        let y1 = mu_bottom as f32;
        quads.extend_from_slice(&[x0, y0, x1, y0, x0, y1, x1, y1]);
        sizes.push(size as f32);
        cursor_x += advance;
    }
    lines.push(RawTextLine {
        text: text.to_owned(),
        quads,
        sizes,
        bbox: [start_x, mu_top, cursor_x, mu_bottom],
        font: st.font.clone(),
    });
    st.x = cursor_x;
}

/// 估算单字符推进宽度（CJK 宽 1.0em，拉丁约 0.55em）。
fn char_advance(ch: char, size: f64) -> f64 {
    if ch.is_ascii() {
        size * 0.55
    } else {
        size
    }
}

/// 提取数字记号值。
fn as_num(tok: &Token) -> Option<f64> {
    match tok {
        Token::Number(n) => Some(*n),
        _ => None,
    }
}

/// 对内容流字符串做轻量词法切分。
fn tokenize(input: &str) -> Vec<Token> {
    let bytes = input.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'%' {
            while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1;
            }
            continue;
        }
        if let Some((tok, next)) = read_token(input, i) {
            out.push(tok);
            i = next;
        } else {
            i += 1;
        }
    }
    out
}

/// 从指定字节偏移读取一个完整词法记号。
fn read_token(input: &str, start: usize) -> Option<(Token, usize)> {
    let bytes = input.as_bytes();
    match bytes[start] {
        b'(' => {
            let (text, consumed) = decode_literal_string(&input[start + 1..]);
            Some((Token::Text(text), start + 1 + consumed))
        }
        b'<' if bytes.get(start + 1) != Some(&b'<') => {
            let end = input[start + 1..].find('>')?;
            let text = decode_hex_string(&input[start + 1..start + 1 + end]);
            Some((Token::Text(text), start + end + 2))
        }
        b'[' => read_array_token(input, start),
        b'/' => {
            let end = scan_word_end(bytes, start + 1);
            Some((Token::Name(input[start + 1..end].to_owned()), end))
        }
        _ => {
            let end = scan_word_end(bytes, start);
            let word = &input[start..end];
            if let Ok(n) = word.parse::<f64>() {
                Some((Token::Number(n), end))
            } else {
                Some((Token::Op(word.to_owned()), end))
            }
        }
    }
}

/// 读取 `[ ... ]` 内容流数组记号。
fn read_array_token(input: &str, start: usize) -> Option<(Token, usize)> {
    let bytes = input.as_bytes();
    let mut items = Vec::new();
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if bytes[i] == b']' {
            return Some((Token::Array(items), i + 1));
        }
        let (tok, next) = read_token(input, i)?;
        items.push(tok);
        i = next;
    }
    Some((Token::Array(items), bytes.len()))
}

/// 扫描普通单词或数字的结束偏移。
fn scan_word_end(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len()
        && !bytes[i].is_ascii_whitespace()
        && !matches!(bytes[i], b'[' | b']' | b'(' | b')' | b'<' | b'>' | b'/')
    {
        i += 1;
    }
    i
}
