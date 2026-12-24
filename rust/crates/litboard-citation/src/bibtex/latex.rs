//! BibTeX 字段中的常见 LaTeX 文本转义。

/// 清除保护括号，转换常见 LaTeX 重音、排版命令和转义。
pub(super) fn clean_latex(raw: &str, literal_tilde: bool) -> String {
    let mut rest = raw;
    let mut out = String::new();
    while let Some(ch) = rest.chars().next() {
        rest = &rest[ch.len_utf8()..];
        match ch {
            '{' | '}' => {}
            '~' if !literal_tilde => out.push(' '),
            '\\' => rest = read_escape(rest, &mut out),
            _ => out.push(ch),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 读取排版转义并转换字符或忽略格式命令。
fn read_escape<'a>(raw: &'a str, out: &mut String) -> &'a str {
    if let Some((accent, tail)) = read_accent(raw) {
        out.push(accent);
        return tail;
    }
    let Some(next) = raw.chars().next() else {
        return raw;
    };
    if !next.is_ascii_alphabetic() {
        out.push(next);
        return &raw[next.len_utf8()..];
    }
    let end = raw
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(raw.len());
    match &raw[..end] {
        "aa" => out.push('å'),
        "AA" => out.push('Å'),
        "ae" => out.push('æ'),
        "AE" => out.push('Æ'),
        "ss" => out.push('ß'),
        "o" => out.push('ø'),
        "O" => out.push('Ø'),
        "textbf" | "textit" | "textrm" | "textsf" | "texttt" | "emph" | "bf" | "it" | "rm"
        | "sf" | "tt" => {}
        _ => out.push(' '),
    }
    &raw[end..]
}

/// 将重音命令及字母转换为带重音字符。
fn read_accent(raw: &str) -> Option<(char, &str)> {
    let mark = raw.chars().next()?;
    let (letters, accents) = match mark {
        '\'' => ("aeiouyAEIOUY", "áéíóúýÁÉÍÓÚÝ"),
        '"' => ("aeiouyAEIOUY", "äëïöüÿÄËÏÖÜŸ"),
        '`' => ("aeiouAEIOU", "àèìòùÀÈÌÒÙ"),
        '^' => ("aeiouAEIOU", "âêîôûÂÊÎÔÛ"),
        '~' => ("naoNAO", "ñãõÑÃÕ"),
        'c' => ("cC", "çÇ"),
        'v' => ("cszCSZ", "čšžČŠŽ"),
        _ => return None,
    };
    let rest = &raw[mark.len_utf8()..];
    let (letter, tail) = if let Some(braced) = rest.strip_prefix('{') {
        let letter = braced.chars().next()?;
        (letter, braced[letter.len_utf8()..].strip_prefix('}')?)
    } else {
        if mark.is_ascii_alphabetic() {
            return None;
        }
        let letter = rest.chars().next()?;
        (letter, &rest[letter.len_utf8()..])
    };
    let idx = letters.chars().position(|c| c == letter)?;
    Some((accents.chars().nth(idx)?, tail))
}
