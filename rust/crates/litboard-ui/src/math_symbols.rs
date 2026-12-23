//! LaTeX 数学 AST、符号映射表与严格对照 `js/markdown.js` 的块级/行内数学边界提取器。

/// 数学文本字体风格。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MathStyle {
    /// 正体文本（`\text` / `\mathrm` / 函数名）。
    Roman,
    /// 粗体数学符号（`\mathbf` / `\boldsymbol`）。
    Bold,
    /// 黑板粗体（`\mathbb`）。
    Blackboard,
    /// 花体数学符号（`\mathcal`）。
    Calligraphic,
}

/// 二维数学公式抽象语法树节点。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MathNode {
    /// 顺序排列的子表达式。
    Seq(Vec<MathNode>),
    /// 斜体变量标识符（如 `x`、`T`、`α`）。
    Ident(String),
    /// 正体数字常量（如 `15`、`0.95`）。
    Number(String),
    /// 数学二元/关系运算符（带两侧呼吸间距）。
    Op(String),
    /// 带样式的文本片段（`\text{...}`、`\sin` 等）。
    Styled(String, MathStyle),
    /// 上下堆叠分式（`\frac{num}{den}`）。
    Frac { num: Box<MathNode>, den: Box<MathNode> },
    /// 上下标组合（`base^{sup}_{sub}`）。
    Script { base: Box<MathNode>, sup: Option<Box<MathNode>>, sub: Option<Box<MathNode>> },
    /// 大型算子（`\sum` / `\prod` / `\int` / `\lim`），块级模式下上下限居中堆叠。
    BigOp { sym: String, sup: Option<Box<MathNode>>, sub: Option<Box<MathNode>> },
    /// 根式（`\sqrt[index]{body}`）。
    Sqrt { index: Option<Box<MathNode>>, body: Box<MathNode> },
    /// 顶部重音/上划线（`\hat` / `\bar` / `\overline` / `\vec` / `\tilde`）。
    Accent { mark: String, overline: bool, body: Box<MathNode> },
    /// 成对定界符（`\left( ... \right)`）。
    Delim { left: String, right: String, body: Box<MathNode> },
    /// 矩阵/方程组/分段函数（`\begin{pmatrix|bmatrix|cases|aligned}...`）。
    Matrix { left: String, right: String, rows: Vec<Vec<MathNode>> },
}

/// 行内切分片段（严格先提取数学公式再解析强调，防止 `_` 与 `*` 被误吞）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InlineSeg<'a> {
    /// 普通或带 Markdown 样式的行内文本。
    Prose(&'a str),
    /// 行内数学公式（`$...$` 或 `\(...\)`）。
    InlineMath(&'a str),
    /// 行内独立展示公式（`$$...$$`）。
    DisplayMath(&'a str),
}

/// 提取完整块级数学环境。
pub(crate) fn extract_math_block(lines: &[&str], start: usize) -> Option<(String, usize)> {
    let first = lines[start].trim();
    if let Some(block) = environment(lines, start) { return Some(block); }
    if let Some(inner) = first.strip_prefix("$$").and_then(|s| s.strip_suffix("$$"))
        && first.len() >= 4
    {
        return Some((inner.trim().to_owned(), start + 1));
    }
    if let Some(inner) = first.strip_prefix(r"\[").and_then(|s| s.strip_suffix(r"\]")) {
        return Some((inner.trim().to_owned(), start + 1));
    }
    let (end_marker, mut body) = if first == "$$" {
        ("$$", Vec::new())
    } else if let Some(rest) = first.strip_prefix("$$") {
        ("$$", vec![rest.trim().to_owned()])
    } else if first == r"\[" {
        (r"\]", Vec::new())
    } else {
        return None;
    };
    for (scan, line) in lines.iter().enumerate().skip(start + 1) {
        let trimmed = line.trim();
        if let Some(before) = trimmed.strip_suffix(end_marker) {
            if !before.trim().is_empty() { body.push(before.trim().to_owned()); }
            return Some((body.join("\n"), scan + 1));
        }
        body.push(trimmed.to_owned());
    }
    None
}

/// 对照 `js/markdown.js` `mathInline` 规则切分行内公式（跳过代码反引号，严守 KaTeX 边界判定）。
pub(crate) fn split_inline_math(line: &str) -> Vec<InlineSeg<'_>> {
    let mut out = Vec::new();
    let (mut pos, mut prose_start) = (0usize, 0usize);
    while pos < line.len() {
        let rest = &line[pos..];
        if rest.starts_with('`') && let Some(close) = rest[1..].find('`') {
            pos += close + 2;
            continue;
        }
        if let Some((seg, consumed)) = match_inline_math_at(line, pos) {
            if pos > prose_start { out.push(InlineSeg::Prose(&line[prose_start..pos])); }
            out.push(seg);
            pos += consumed;
            prose_start = pos;
            continue;
        }
        pos += rest.chars().next().map_or(1, char::len_utf8);
    }
    if prose_start < line.len() {
        out.push(InlineSeg::Prose(&line[prose_start..]));
    }
    out
}

/// 在字节偏移 `pos` 处尝试匹配 `$$...$$`、`\(...\)` 或符合 KaTeX 边界规则的 `$...$`。
fn match_inline_math_at(line: &str, pos: usize) -> Option<(InlineSeg<'_>, usize)> {
    let rest = &line[pos..];
    if let Some(after) = rest.strip_prefix("$$") {
        let close = after.find("$$")?;
        let body = after[..close].trim();
        return (!body.is_empty() && !body.contains('\n')).then_some((InlineSeg::DisplayMath(body), close + 4));
    }
    if let Some(after) = rest.strip_prefix(r"\(") {
        let close = after.find(r"\)")?;
        let body = after[..close].trim();
        return (!body.is_empty()).then_some((InlineSeg::InlineMath(body), close + 4));
    }
    if !rest.starts_with('$') { return None; }
    if pos > 0 && line[..pos].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$') {
        return None;
    }
    let after = &rest[1..];
    if after.chars().next().is_none_or(char::is_whitespace) { return None; }
    let close = find_unescaped_dollar(after)?;
    let body = &after[..close];
    if body.is_empty() || body.contains('\n') || body.chars().next_back().is_some_and(char::is_whitespace) {
        return None;
    }
    if after[close + 1..].chars().next().is_some_and(|c| c.is_ascii_digit()) { return None; }
    Some((InlineSeg::InlineMath(body), close + 2))
}

/// 查找下一个未转义的 `$` 字节偏移（跳过 `\$`）。
fn find_unescaped_dollar(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' { i += 2; continue; }
        if bytes[i] == b'$' { return Some(i); }
        i += 1;
    }
    None
}

/// 映射转义标点符号（如 `\|`、`\{`、`\,`、`\%`）。
pub(crate) fn parse_escaped_punct(ch: char) -> MathNode {
    match ch {
        '|' => MathNode::Styled("‖".into(), MathStyle::Roman),
        ',' | ';' | ':' | ' ' => MathNode::Styled(" ".into(), MathStyle::Roman),
        '!' => MathNode::Styled(String::new(), MathStyle::Roman),
        _ => MathNode::Styled(ch.to_string(), MathStyle::Roman),
    }
}

/// 映射 LaTeX 符号命令、希腊字母、大型算子与标准函数名。
pub(crate) fn map_symbol_command(cmd: &str) -> MathNode {
    if let Some(sym) = big_op_symbol(cmd) {
        return MathNode::BigOp { sym: sym.into(), sup: None, sub: None };
    }
    if matches!(
        cmd,
        "sin" | "cos" | "tan" | "cot" | "sec" | "csc" | "arcsin" | "arccos" | "arctan"
            | "sinh" | "cosh" | "tanh" | "log" | "ln" | "exp" | "max" | "min" | "sup" | "inf"
            | "arg" | "argmin" | "argmax" | "det" | "dim" | "ker" | "Pr" | "gcd" | "mod" | "softmax"
    ) {
        return MathNode::Styled(cmd.to_owned(), MathStyle::Roman);
    }
    if let Some(op) = operator_symbol(cmd) {
        return MathNode::Op(op.into());
    }
    if let Some(g) = greek_or_misc_symbol(cmd) {
        return MathNode::Ident(g.into());
    }
    MathNode::Styled(cmd.to_owned(), MathStyle::Roman)
}

/// 匹配大型算子符号。
fn big_op_symbol(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "sum" => "∑", "prod" => "∏", "coprod" => "∐", "int" => "∫", "iint" => "∬",
        "iiint" => "∭", "oint" => "∮", "bigcup" => "⋃", "bigcap" => "⋂",
        "bigoplus" => "⨁", "bigotimes" => "⨂", "lim" => "lim", _ => return None,
    })
}

/// 匹配二元运算符、关系符与箭头。
fn operator_symbol(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "times" => "×", "cdot" => "·", "pm" => "±", "mp" => "∓", "div" => "÷",
        "leq" | "le" => "≤", "geq" | "ge" => "≥", "neq" | "ne" => "≠", "approx" => "≈",
        "equiv" => "≡", "sim" => "∼", "simeq" => "≃", "cong" => "≅", "propto" => "∝",
        "ll" => "≪", "gg" => "≫", "in" => "∈", "notin" => "∉", "ni" => "∋",
        "subset" => "⊂", "subseteq" => "⊆", "supset" => "⊃", "supseteq" => "⊇",
        "cup" => "∪", "cap" => "∩", "setminus" => "∖", "oplus" => "⊕", "otimes" => "⊗",
        "circ" => "∘", "to" | "rightarrow" => "→", "leftarrow" => "←", "leftrightarrow" => "↔",
        "Rightarrow" | "implies" => "⇒", "Leftarrow" => "⇐", "Leftrightarrow" | "iff" => "⇔",
        "mapsto" => "↦", "land" | "wedge" => "∧", "lor" | "vee" => "∨", "perp" => "⊥",
        "parallel" => "∥", "mid" => "∣", _ => return None,
    })
}

/// 匹配希腊字母与常用数学常量符号。
fn greek_or_misc_symbol(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "alpha" => "α", "beta" => "β", "gamma" => "γ", "delta" => "δ",
        "epsilon" => "ϵ", "varepsilon" => "ε", "zeta" => "ζ", "eta" => "η",
        "theta" => "θ", "vartheta" => "ϑ", "iota" => "ι", "kappa" => "κ",
        "lambda" => "λ", "mu" => "μ", "nu" => "ν", "xi" => "ξ", "pi" => "π",
        "rho" => "ρ", "sigma" => "σ", "tau" => "τ", "upsilon" => "υ",
        "phi" => "ϕ", "varphi" => "φ", "chi" => "χ", "psi" => "ψ", "omega" => "ω",
        "Gamma" => "Γ", "Delta" => "Δ", "Theta" => "Θ", "Lambda" => "Λ",
        "Xi" => "Ξ", "Pi" => "Π", "Sigma" => "Σ", "Phi" => "Φ", "Psi" => "Ψ", "Omega" => "Ω",
        "infty" => "∞", "partial" => "∂", "nabla" => "∇", "forall" => "∀", "exists" => "∃",
        "neg" | "lnot" => "¬", "emptyset" | "varnothing" => "∅", "ell" => "ℓ", "hbar" => "ℏ",
        "dots" | "ldots" => "…", "cdots" => "⋯", "vdots" => "⋮", "ddots" => "⋱",
        "therefore" => "∴", "because" => "∵", "angle" => "∠", "degree" => "°",
        "Re" => "ℜ", "Im" => "ℑ", "aleph" => "ℵ", _ => return None,
    })
}

/// 映射 `\mathbb{...}` 常用黑板粗体字母。
pub(crate) fn map_blackboard(s: &str) -> String {
    s.chars().map(|c| match c {
        'R' => 'ℝ', 'N' => 'ℕ', 'Z' => 'ℤ', 'Q' => 'ℚ', 'C' => 'ℂ',
        'E' => '𝔼', 'P' => 'ℙ', 'H' => 'ℍ', 'F' => '𝔽', _ => c,
    }).collect()
}

/// 映射 `\mathcal{...}` 常用花体字母（如损失函数 `\mathcal{L}`）。
pub(crate) fn map_calligraphic(s: &str) -> String {
    s.chars().map(|c| match c {
        'L' => 'ℒ', 'N' => '𝒩', 'O' => '𝒪', 'D' => '𝒟', 'F' => 'ℱ',
        'H' => 'ℋ', 'M' => 'ℳ', 'P' => '𝒫', 'R' => 'ℛ', 'S' => '𝒮',
        'X' => '𝒳', 'Y' => '𝒴', _ => c,
    }).collect()
}

/// 将常见重音标记映射为 Unicode 组合变音符号（保持单字母重音与基线对齐）。
pub(crate) fn combining_accent(mark: &str) -> Option<char> {
    match mark {
        "^" => Some('\u{0302}'),
        "~" => Some('\u{0303}'),
        "·" => Some('\u{0307}'),
        "··" => Some('\u{0308}'),
        "→" => Some('\u{20D7}'),
        _ => None,
    }
}

/// 判断一行是否为 Markdown 表格行（至少含两个 `|`）。
pub(crate) fn is_table_line(trimmed: &str) -> bool {
    trimmed.starts_with('|') && trimmed.ends_with('|') && trimmed.matches('|').count() >= 2
}

/// 判断一行是否为 Markdown 表格分隔行（如 `| --- | :---: |`）。
pub(crate) fn is_table_sep(trimmed: &str) -> bool {
    is_table_line(trimmed) && trimmed.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) && trimmed.contains('-')
}

/// 拆分单行 Markdown 表格单元格文本（清理简单包裹反引号与粗体星号）。
pub(crate) fn split_table_cells(trimmed: &str) -> Vec<String> {
    trimmed.trim_matches('|').split('|').map(|s| s.trim().trim_matches('`').trim_matches('*').to_owned()).collect()
}

/// 截取完整的多行数学环境。
fn environment(lines: &[&str], start: usize) -> Option<(String, usize)> {
    let first = lines[start].trim();
    if let Some((env, _)) = first.strip_prefix(r"\begin{").and_then(|s| s.split_once('}'))
        && matches!(env, "align" | "aligned" | "cases" | "matrix" | "pmatrix" | "bmatrix" | "vmatrix")
    {
        let end = format!(r"\end{{{env}}}");
        let last = start + lines[start..].iter().position(|s| s.trim().ends_with(&end))?;
        return Some((lines[start..=last].join(" "), last + 1));
    }
    None
}

/// 多行环境应构造两行二维数学节点。
#[test]
fn display_environments() {
    for env in ["align","aligned","cases","matrix","pmatrix","bmatrix","vmatrix"] {
        let source = format!("\\begin{{{env}}}\na&b\\\\\nc&d\n\\end{{{env}}}");
        let (body,n) = extract_math_block(&source.lines().collect::<Vec<_>>(),0).unwrap();
        assert_eq!(n,4);
        let MathNode::Matrix { rows, .. } = crate::math_parser::parse_latex(&body) else { panic!("matrix") };
        assert_eq!(rows.len(),2);
        assert!(rows.iter().all(|row| row.len() == 2));
    }
}
