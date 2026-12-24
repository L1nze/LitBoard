//! 查询词法分析，保留引号短语和正则。

use crate::{QueryError, QueryRegex};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Token {
    LParen,
    RParen,
    And,
    Or,
    Not,
    Word(String, bool),
    Regex(QueryRegex),
}

/// 切分词元，独立识别引号短语和 /正则/。
pub(super) fn tokenize(input: &str) -> Result<Vec<Token>, QueryError> {
    let chars: Vec<char> = input.chars().collect();
    let (mut i, mut out) = (0, Vec::new());
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        out.push(read_nonspace(&chars, &mut i)?);
    }
    Ok(out)
}

/// 识别括号、否定符、正则或普通词元。
fn read_nonspace(chars: &[char], i: &mut usize) -> Result<Token, QueryError> {
    Ok(match chars[*i] {
        '(' => {
            *i += 1;
            Token::LParen
        }
        ')' => {
            *i += 1;
            Token::RParen
        }
        '!' => {
            *i += 1;
            Token::Not
        }
        '-' if *i + 1 < chars.len() && !chars[*i + 1].is_whitespace() => {
            *i += 1;
            Token::Not
        }
        '/' => Token::Regex(read_regex(chars, i)?),
        _ => read_token(chars, i)?,
    })
}

/// 区分布尔操作符与普通词及引号短语。
fn read_token(chars: &[char], idx: &mut usize) -> Result<Token, QueryError> {
    let exact = chars[*idx] == '"';
    let word = read_word(chars, idx)?;
    Ok(match (word.as_str(), exact) {
        ("AND", false) => Token::And,
        ("OR", false) => Token::Or,
        ("NOT", false) => Token::Not,
        _ => Token::Word(word, exact),
    })
}

/// 读取词及引号内文本，拒绝未闭合引号。
fn read_word(chars: &[char], idx: &mut usize) -> Result<String, QueryError> {
    let mut buf = String::new();
    let mut in_quote = false;
    while *idx < chars.len() {
        let c = chars[*idx];
        if c == '"' {
            in_quote = !in_quote;
            *idx += 1;
            continue;
        }
        if !in_quote && (c.is_whitespace() || c == '(' || c == ')') {
            break;
        }
        buf.push(c);
        *idx += 1;
    }
    if in_quote {
        return Err(QueryError("引号未闭合".into()));
    }
    Ok(buf)
}

/// 读取并校验正则表达式，识别转义斜线。
fn read_regex(chars: &[char], idx: &mut usize) -> Result<QueryRegex, QueryError> {
    *idx += 1;
    let mut source = String::new();
    let mut escaped = false;
    while let Some(&ch) = chars.get(*idx) {
        *idx += 1;
        if ch == '/' && !escaped {
            return QueryRegex::parse(source);
        }
        source.push(ch);
        escaped = ch == '\\' && !escaped;
    }
    Err(QueryError("正则未闭合".into()))
}
