//! 查询字符串词法分析与递归下降语法解析器（对齐 `js/query.js`）。

use crate::ast::{CmpOp, QUERY_AST_VERSION, QueryAst, QueryError, QueryExpr, SubCond};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    LParen,
    RParen,
    And,
    Or,
    Not,
    Word(String),
}

/// 将原始检索串切分为词法单元。
fn tokenize(input: &str) -> Result<Vec<Token>, QueryError> {
    let chars: Vec<char> = input.chars().collect();
    let (mut i, mut out) = (0, Vec::new());
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() { i += 1; continue; }
        if ch == '(' { out.push(Token::LParen); i += 1; continue; }
        if ch == ')' { out.push(Token::RParen); i += 1; continue; }
        if ch == '!' || (ch == '-' && i + 1 < chars.len() && !chars[i + 1].is_whitespace()) {
            out.push(Token::Not);
            i += 1;
            continue;
        }
        let word = read_word(&chars, &mut i)?;
        match word.as_str() {
            "AND" => out.push(Token::And),
            "OR" => out.push(Token::Or),
            "NOT" => out.push(Token::Not),
            _ => out.push(Token::Word(word)),
        }
    }
    Ok(out)
}

/// 读取一个完整词元（保留引号内空格，自动剥离外层双引号）。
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

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn parse_or(&mut self) -> Result<QueryExpr, QueryError> {
        let mut items = vec![self.parse_and()?];
        while matches!(self.peek(), Some(Token::Or)) {
            self.pos += 1;
            items.push(self.parse_and()?);
        }
        Ok(if items.len() == 1 {
            items.pop().unwrap_or(QueryExpr::Or { children: Vec::new() })
        } else {
            QueryExpr::Or { children: items }
        })
    }

    fn parse_and(&mut self) -> Result<QueryExpr, QueryError> {
        let mut items = vec![self.parse_unary()?];
        while let Some(tok) = self.peek() {
            if matches!(tok, Token::Or | Token::RParen) {
                break;
            }
            if matches!(tok, Token::And) {
                self.pos += 1;
            }
            items.push(self.parse_unary()?);
        }
        Ok(if items.len() == 1 {
            items.pop().unwrap_or(QueryExpr::And { children: Vec::new() })
        } else {
            QueryExpr::And { children: items }
        })
    }

    fn parse_unary(&mut self) -> Result<QueryExpr, QueryError> {
        if matches!(self.peek(), Some(Token::Not)) {
            self.pos += 1;
            return Ok(QueryExpr::Not { child: Box::new(self.parse_unary()?) });
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<QueryExpr, QueryError> {
        match self.peek().cloned() {
            Some(Token::LParen) => {
                self.pos += 1;
                let expr = self.parse_or()?;
                if !matches!(self.peek(), Some(Token::RParen)) {
                    return Err(QueryError("括号未闭合".into()));
                }
                self.pos += 1;
                Ok(expr)
            }
            Some(Token::Word(w)) => {
                self.pos += 1;
                if matches!(self.peek(), Some(Token::LParen))
                    && matches!(w.to_ascii_lowercase().as_str(), "ann" | "note")
                {
                    return self.parse_group(&w.to_ascii_lowercase());
                }
                Ok(parse_atom(&w))
            }
            _ => Err(QueryError("意外的查询语法结尾".into())),
        }
    }

    fn parse_group(&mut self, kind: &str) -> Result<QueryExpr, QueryError> {
        self.pos += 1;
        let mut conds = Vec::new();
        let mut pending_not = false;
        while !matches!(self.peek(), Some(Token::RParen) | None) {
            match self.peek().cloned() {
                Some(Token::Not) => {
                    pending_not = !pending_not;
                    self.pos += 1;
                }
                Some(Token::Word(w)) => {
                    self.pos += 1;
                    conds.push(parse_sub_cond(&w, pending_not));
                    pending_not = false;
                }
                _ => {
                    self.pos += 1;
                }
            }
        }
        if !matches!(self.peek(), Some(Token::RParen)) {
            return Err(QueryError(format!("{kind}(...) 括号未闭合")));
        }
        self.pos += 1;
        Ok(if kind == "ann" { QueryExpr::AnnGroup { conds } } else { QueryExpr::NoteGroup { conds } })
    }
}

/// 将单个词元拆解为字段过滤、快捷谓词或自由检索词。
fn parse_atom(word: &str) -> QueryExpr {
    for (sep, op) in [(">=", CmpOp::Ge), ("<=", CmpOp::Le), (">", CmpOp::Gt), ("<", CmpOp::Lt), (":", CmpOp::Eq)] {
        if let Some((lhs, rhs)) = word.split_once(sep) && !lhs.is_empty() && !rhs.is_empty() {
            let key = lhs.to_ascii_lowercase();
            if op == CmpOp::Eq {
                return match key.as_str() {
                    "has" => QueryExpr::Has { target: rhs.to_ascii_lowercase() },
                    "missing" => QueryExpr::Missing { target: rhs.to_ascii_lowercase() },
                    "is" => QueryExpr::Is { state: rhs.to_ascii_lowercase() },
                    "folder" => QueryExpr::Folder { name: rhs.to_owned() },
                    _ => QueryExpr::Field { field: normalize_field(&key), op, value: rhs.to_owned() },
                };
            }
            return QueryExpr::Field { field: normalize_field(&key), op, value: rhs.to_owned() };
        }
    }
    QueryExpr::Term { value: word.to_owned() }
}

/// 解析跨层级组内的单个子条件（支持 `!` / `NOT` 取反）。
fn parse_sub_cond(word: &str, negated: bool) -> SubCond {
    for (sep, op) in [(">=", CmpOp::Ge), ("<=", CmpOp::Le), (">", CmpOp::Gt), ("<", CmpOp::Lt), (":", CmpOp::Eq)] {
        if let Some((lhs, rhs)) = word.split_once(sep) && !lhs.is_empty() && !rhs.is_empty() {
            return SubCond { field: lhs.to_ascii_lowercase(), op, value: rhs.to_owned(), negated };
        }
    }
    SubCond { field: String::new(), op: CmpOp::Eq, value: word.to_owned(), negated }
}

/// 归一化字段别名到主模型字段名。
fn normalize_field(key: &str) -> String {
    match key {
        "author" | "authors" => "authors",
        "journal" | "venue" => "venue",
        "tag" | "tags" => "tags",
        "type" | "entrytype" => "entryType",
        "cited" | "citations" => "citations",
        "bibkey" | "key" => "key",
        "note" | "notes" => "notes",
        other => other,
    }
    .to_owned()
}

/// 解析检索字符串为版本化 `QueryAst`。
pub fn parse_query(input: &str) -> Result<QueryAst, QueryError> {
    let tokens = tokenize(input)?;
    if tokens.is_empty() {
        return Ok(QueryAst { version: QUERY_AST_VERSION, root: None });
    }
    let mut parser = Parser { tokens, pos: 0 };
    let root = parser.parse_or()?;
    if parser.pos < parser.tokens.len() {
        return Err(QueryError("多余的右括号或语法片段".into()));
    }
    Ok(QueryAst { version: QUERY_AST_VERSION, root: Some(root) })
}
