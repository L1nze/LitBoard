//! 递归下降 LaTeX 数学公式解析器：将 TeX 源码解析为二维排版 AST（`MathNode`）。
//! 支持分式、上下标、大型算子、根式、重音、自适应括号与矩阵/分段函数。

pub(crate) use crate::math_symbols::{MathNode, MathStyle};
use crate::math_symbols::{
    map_blackboard, map_calligraphic, map_symbol_command, parse_escaped_punct,
};

/// 限制单个公式的排版开销。
pub(crate) fn parse_latex(input: &str) -> MathNode {
    if input.len() > 8192 { return MathNode::Styled(input.into(), MathStyle::Roman); }
    let mut parser = Parser { src: input.trim(), pos: 0, depth: 0 };
    parser.parse_seq(&[])
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    /// 返回剩余未解析切片。
    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    /// 跳过空白字符。
    fn skip_ws(&mut self) {
        let trimmed = self.rest().trim_start();
        self.pos = self.src.len() - trimmed.len();
    }

    /// 解析直到遇到任一停止标记或输入末尾的节点序列。
    fn parse_seq(&mut self, stops: &[&str]) -> MathNode {
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            if self.pos >= self.src.len() || stops.iter().any(|s| self.rest().starts_with(s)) {
                break;
            }
            if let Some(node) = self.parse_scripted_atom() {
                items.push(node);
            }
        }
        if items.len() == 1 { items.pop().unwrap_or(MathNode::Seq(Vec::new())) } else { MathNode::Seq(items) }
    }

    /// 解析单个原子并附着随后的任意顺序 `^` 与 `_` 上下标。
    fn parse_scripted_atom(&mut self) -> Option<MathNode> {
        let base = self.parse_atom()?;
        let (mut sup, mut sub) = (None, None);
        loop {
            self.skip_ws();
            if self.rest().starts_with('^') {
                self.pos += 1;
                sup = Some(Box::new(self.parse_group_or_atom()));
            } else if self.rest().starts_with('_') {
                self.pos += 1;
                sub = Some(Box::new(self.parse_group_or_atom()));
            } else {
                break;
            }
        }
        if sup.is_none() && sub.is_none() {
            return Some(base);
        }
        if let MathNode::BigOp { sym, .. } = base {
            return Some(MathNode::BigOp { sym, sup, sub });
        }
        Some(MathNode::Script { base: Box::new(base), sup, sub })
    }

    /// 解析 `{...}` 花括号组或单个原子（用于分式、根式、上下标参数）。
    fn parse_group_or_atom(&mut self) -> MathNode {
        self.skip_ws();
        if self.rest().starts_with('{') {
            self.pos += 1;
            let inner = self.parse_seq(&["}"]);
            if self.rest().starts_with('}') {
                self.pos += 1;
            }
            return inner;
        }
        self.parse_atom().unwrap_or_else(|| MathNode::Seq(Vec::new()))
    }

    /// 限制所有命令及分组的递归深度。
    fn parse_atom(&mut self) -> Option<MathNode> {
        if self.depth >= 20 {
            self.pos = self.src.len();
            return None;
        }
        self.depth += 1;
        let result = self.atom();
        self.depth -= 1;
        result
    }

    /// 读取单个数学原子。
    fn atom(&mut self) -> Option<MathNode> {
        self.skip_ws();
        let ch = self.rest().chars().next()?;
        match ch {
            '{' => Some(self.parse_group_or_atom()),
            '}' => { self.pos += 1; None }
            '\\' => self.parse_command(),
            '0'..='9' => Some(self.parse_number()),
            '=' | '+' | '<' | '>' => {
                self.pos += 1;
                Some(MathNode::Op(ch.to_string()))
            }
            '-' => {
                self.pos += 1;
                Some(MathNode::Op("−".into()))
            }
            ',' | ';' | ':' | '(' | ')' | '[' | ']' | '|' | '/' | '!' | '.' => {
                self.pos += 1;
                Some(MathNode::Styled(ch.to_string(), MathStyle::Roman))
            }
            '\'' => {
                self.pos += 1;
                Some(MathNode::Styled("′".into(), MathStyle::Roman))
            }
            _ => {
                self.pos += ch.len_utf8();
                Some(MathNode::Ident(ch.to_string()))
            }
        }
    }

    /// 解析连续数字与小数点。
    fn parse_number(&mut self) -> MathNode {
        let start = self.pos;
        let len = self.rest().bytes().take_while(|b| b.is_ascii_digit() || *b == b'.').count();
        self.pos += len;
        MathNode::Number(self.src[start..self.pos].to_owned())
    }

    /// 解析反斜杠引导的 LaTeX 命令。
    fn parse_command(&mut self) -> Option<MathNode> {
        self.pos += 1;
        let ch = self.rest().chars().next()?;
        if !ch.is_ascii_alphabetic() {
            self.pos += ch.len_utf8();
            return Some(parse_escaped_punct(ch));
        }
        let start = self.pos;
        while let Some(c) = self.rest().chars().next() {
            if c.is_ascii_alphabetic() { self.pos += 1; } else { break; }
        }
        let cmd = &self.src[start..self.pos];
        self.dispatch_command(cmd)
    }

    /// 按命令名分发至分式、根式、重音、定界符、矩阵、样式文本或符号表。
    fn dispatch_command(&mut self, cmd: &str) -> Option<MathNode> {
        match cmd {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let num = Box::new(self.parse_group_or_atom());
                let den = Box::new(self.parse_group_or_atom());
                Some(MathNode::Frac { num, den })
            }
            "sqrt" => Some(self.parse_sqrt()),
            "left" => Some(self.parse_left_right()),
            "begin" => Some(self.parse_environment()),
            "text" | "textrm" | "mathrm" | "operatorname" | "mbox" => Some(self.parse_styled(MathStyle::Roman)),
            "mathbf" | "boldsymbol" | "bm" | "textbf" => Some(self.parse_styled(MathStyle::Bold)),
            "mathbb" => Some(self.parse_styled(MathStyle::Blackboard)),
            "mathcal" | "mathscr" => Some(self.parse_styled(MathStyle::Calligraphic)),
            "hat" | "widehat" => Some(self.parse_accent("^", false)),
            "bar" | "overline" => Some(self.parse_accent("", true)),
            "tilde" | "widetilde" => Some(self.parse_accent("~", false)),
            "vec" => Some(self.parse_accent("→", false)),
            "dot" => Some(self.parse_accent("·", false)),
            "ddot" => Some(self.parse_accent("··", false)),
            "limits" | "nolimits" | "displaystyle" | "textstyle" | "big" | "Big" | "bigg" | "Bigg" => None,
            "quad" => Some(MathNode::Styled("  ".into(), MathStyle::Roman)),
            "qquad" => Some(MathNode::Styled("    ".into(), MathStyle::Roman)),
            _ => Some(map_symbol_command(cmd)),
        }
    }

    /// 解析 `\sqrt[n]{body}` 根式。
    fn parse_sqrt(&mut self) -> MathNode {
        self.skip_ws();
        let index = if self.rest().starts_with('[') {
            self.pos += 1;
            let idx = self.parse_seq(&["]"]);
            if self.rest().starts_with(']') { self.pos += 1; }
            Some(Box::new(idx))
        } else {
            None
        };
        let body = Box::new(self.parse_group_or_atom());
        MathNode::Sqrt { index, body }
    }

    /// 解析 `\hat{x}` / `\overline{x}` 顶部重音。
    fn parse_accent(&mut self, mark: &str, overline: bool) -> MathNode {
        let body = Box::new(self.parse_group_or_atom());
        MathNode::Accent { mark: mark.to_owned(), overline, body }
    }

    /// 解析 `\text{...}` / `\mathbb{R}` 等样式文本参数。
    fn parse_styled(&mut self, style: MathStyle) -> MathNode {
        self.skip_ws();
        let raw = self.take_braced_raw();
        let mapped = match style {
            MathStyle::Blackboard => map_blackboard(&raw),
            MathStyle::Calligraphic => map_calligraphic(&raw),
            _ => raw,
        };
        MathNode::Styled(mapped, style)
    }

    /// 解析 `\left<d1> ... \right<d2>` 成对定界符。
    fn parse_left_right(&mut self) -> MathNode {
        let left = self.parse_delim_token();
        let body = Box::new(self.parse_seq(&["\\right"]));
        let right = if self.rest().starts_with("\\right") {
            self.pos += 6;
            self.parse_delim_token()
        } else {
            String::new()
        };
        MathNode::Delim { left, right, body }
    }

    /// 读取 `\left` 或 `\right` 后的定界符记号（`.` 表示隐藏单侧）。
    fn parse_delim_token(&mut self) -> String {
        self.skip_ws();
        if self.rest().starts_with("\\{") { self.pos += 2; return "{".into(); }
        if self.rest().starts_with("\\}") { self.pos += 2; return "}".into(); }
        if self.rest().starts_with("\\|") { self.pos += 2; return "‖".into(); }
        if self.rest().starts_with("\\langle") { self.pos += 7; return "⟨".into(); }
        if self.rest().starts_with("\\rangle") { self.pos += 7; return "⟩".into(); }
        if let Some(c) = self.rest().chars().next() {
            self.pos += c.len_utf8();
            return if c == '.' { String::new() } else { c.to_string() };
        }
        String::new()
    }

    /// 解析多行方程、矩阵与分段函数。
    fn parse_environment(&mut self) -> MathNode {
        let env = self.take_braced_raw();
        let end_tag = format!("\\end{{{env}}}");
        let (left, right) = match env.as_str() {
            "align" | "aligned" | "matrix" => ("", ""),
            "pmatrix" => ("(", ")"), "bmatrix" => ("[", "]"), "Bmatrix" => ("{", "}"),
            "vmatrix" => ("|", "|"), "Vmatrix" => ("‖", "‖"), "cases" => ("{", ""),
            _ => ("", ""),
        };
        let mut rows = Vec::new();
        let mut cur_row = Vec::new();
        while self.pos < self.src.len() && !self.rest().starts_with(&end_tag) {
            if rows.len() >= 64 || cur_row.len() >= 32 { self.pos = self.src.len(); break; }
            cur_row.push(self.parse_seq(&["&", "\\\\", &end_tag]));
            if self.rest().starts_with('&') {
                self.pos += 1;
            } else if self.rest().starts_with("\\\\") {
                self.pos += 2;
                rows.push(std::mem::take(&mut cur_row));
            } else {
                break;
            }
        }
        if !cur_row.is_empty() { rows.push(cur_row); }
        if self.rest().starts_with(&end_tag) { self.pos += end_tag.len(); }
        MathNode::Matrix { left: left.into(), right: right.into(), rows }
    }

    /// 读取 `{...}` 原始文本（支持嵌套花括号平衡）。
    fn take_braced_raw(&mut self) -> String {
        self.skip_ws();
        if !self.rest().starts_with('{') {
            return self.rest().chars().next().map(|c| { self.pos += c.len_utf8(); c.to_string() }).unwrap_or_default();
        }
        self.pos += 1;
        let start = self.pos;
        let mut depth = 1usize;
        while let Some(c) = self.rest().chars().next() {
            self.pos += c.len_utf8();
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 { return self.src[start..self.pos - 1].to_owned(); }
                }
                _ => {}
            }
        }
        self.src[start..self.pos].to_owned()
    }
}

#[cfg(test)]
#[path = "math_limits.rs"]
mod limits;
