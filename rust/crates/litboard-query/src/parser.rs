//! 布尔语法与跨层级对象组解析。

use crate::ast::{ObjectScope, QUERY_AST_VERSION, QueryAst, QueryError, QueryExpr};
use crate::lexer::{Token, tokenize};
use crate::query_fields::parse_atom;

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    /// 解析由或操作符连接的查询表达式。
    fn parse_or(&mut self, scope: Option<ObjectScope>) -> Result<QueryExpr, QueryError> {
        let mut items = vec![self.parse_and(scope)?];
        while matches!(self.peek(), Some(Token::Or)) {
            self.pos += 1;
            items.push(self.parse_and(scope)?);
        }
        Ok(if items.len() == 1 {
            items.remove(0)
        } else {
            QueryExpr::Or { children: items }
        })
    }

    /// 解析显式及隐式的与操作符表达式。
    fn parse_and(&mut self, scope: Option<ObjectScope>) -> Result<QueryExpr, QueryError> {
        let mut items = vec![self.parse_unary(scope)?];
        while let Some(tok) = self.peek() {
            if matches!(tok, Token::Or | Token::RParen) {
                break;
            }
            if matches!(tok, Token::And) {
                self.pos += 1;
            }
            items.push(self.parse_unary(scope)?);
        }
        Ok(if items.len() == 1 {
            items.remove(0)
        } else {
            QueryExpr::And { children: items }
        })
    }

    /// 递归解析一元否定及其操作对象。
    fn parse_unary(&mut self, scope: Option<ObjectScope>) -> Result<QueryExpr, QueryError> {
        if matches!(self.peek(), Some(Token::Not)) {
            self.pos += 1;
            return Ok(QueryExpr::Not {
                child: Box::new(self.parse_unary(scope)?),
            });
        }
        self.parse_primary(scope)
    }

    /// 解析基本词、括号表达式、实体组及正则。
    fn parse_primary(&mut self, scope: Option<ObjectScope>) -> Result<QueryExpr, QueryError> {
        let token = self
            .peek()
            .cloned()
            .ok_or_else(|| QueryError("意外的查询语法结尾".into()))?;
        self.pos += 1;
        match token {
            Token::LParen => self.parse_parenthesized(scope),
            Token::Word(word, exact) => {
                if !exact
                    && scope.is_none()
                    && matches!(self.peek(), Some(Token::LParen))
                    && let Some(kind) = group_scope(&word)
                {
                    self.pos += 1;
                    return Ok(QueryExpr::ObjectGroup {
                        scope: kind,
                        child: Box::new(self.parse_parenthesized(Some(kind))?),
                    });
                }
                parse_atom(&word, exact, scope)
            }
            Token::Regex(pattern) if scope.is_none() => Ok(QueryExpr::Regex { pattern }),
            _ => Err(QueryError("意外的查询语法片段".into())),
        }
    }

    /// 解析括号内表达式并检查右括号闭合。
    fn parse_parenthesized(&mut self, scope: Option<ObjectScope>) -> Result<QueryExpr, QueryError> {
        let expr = self.parse_or(scope)?;
        if !matches!(self.peek(), Some(Token::RParen)) {
            return Err(QueryError("括号未闭合".into()));
        }
        self.pos += 1;
        Ok(expr)
    }
}

/// 识别批注、笔记及附件对象组名称。
fn group_scope(word: &str) -> Option<ObjectScope> {
    match word.to_ascii_lowercase().as_str() {
        "ann" => Some(ObjectScope::Annotation),
        "note" => Some(ObjectScope::Note),
        "attachment" | "att" => Some(ObjectScope::Attachment),
        _ => None,
    }
}

/// 解析版本化查询 AST，非法语法返回明确错误。
pub fn parse_query(input: &str) -> Result<QueryAst, QueryError> {
    let tokens = tokenize(input)?;
    if tokens.is_empty() {
        return Ok(QueryAst {
            version: QUERY_AST_VERSION,
            root: None,
        });
    }
    let mut parser = Parser { tokens, pos: 0 };
    let root = parser.parse_or(None)?;
    if parser.pos < parser.tokens.len() {
        return Err(QueryError("多余的右括号或语法片段".into()));
    }
    Ok(QueryAst {
        version: QUERY_AST_VERSION,
        root: Some(root),
    })
}
