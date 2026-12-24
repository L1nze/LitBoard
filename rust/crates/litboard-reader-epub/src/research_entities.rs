//! 单次实体解码，仅解析标准 XML、常用 HTML/数学实体和字符引用。

use quick_xml::{
    escape::{resolve_xml_entity, unescape_with},
    events::BytesRef,
};

/// 解码数字字符引用或允许的命名实体。
pub(super) fn reference(entity: &BytesRef<'_>) -> String {
    if let Ok(Some(ch)) = entity.resolve_char_ref() {
        return ch.to_string();
    }
    named(entity.as_ref()).to_owned()
}

/// 解码属性实体，容错保留未转义的与号。
pub(super) fn decode_attribute(value: &str) -> String {
    unescape_with(value, |name| Some(named(name)))
        .map(|text| text.into_owned())
        .unwrap_or_else(|_| recover_attribute(value))
}

/// HTML 中未转义的普通 & 仍是正文；完整引用只解码一次。
fn recover_attribute(mut rest: &str) -> String {
    let mut output = String::new();
    while let Some((before, after)) = rest.split_once('&') {
        output.push_str(before);
        if let Some(end) = after.find(|ch: char| matches!(ch, '&' | ';') || ch.is_whitespace())
            && after.as_bytes()[end] == b';'
        {
            let encoded = &rest[before.len()..before.len() + end + 2];
            let decoded = unescape_with(encoded, |name| Some(named(name)));
            output.push_str(decoded.as_deref().unwrap_or("�"));
            rest = &after[end + 1..];
        } else {
            output.push('&');
            rest = after;
        }
    }
    output.push_str(rest);
    output
}

/// 查找标准和常见实体，未知名称返回替代字符。
fn named(name: &str) -> &'static str {
    resolve_xml_entity(name)
        .or_else(|| ENTITIES.binary_search_by(|(key, _)| key.cmp(&name)).ok().map(|index| ENTITIES[index].1))
        .unwrap_or("�")
}

// 常见 HTML 与 MathML 命名实体，按名称排序；自定义 DTD 实体从不展开。
const ENTITIES: &[(&str, &str)] = &[
    ("Alpha", "Α"),
    ("ApplyFunction", "\u{2061}"),
    ("Because", "∵"),
    ("Beta", "Β"),
    ("Chi", "Χ"),
    ("Congruent", "≡"),
    ("ContourIntegral", "∮"),
    ("Del", "∇"),
    ("Delta", "Δ"),
    ("DoubleRightArrow", "⇒"),
    ("Element", "∈"),
    ("Epsilon", "Ε"),
    ("Eta", "Η"),
    ("Exists", "∃"),
    ("ForAll", "∀"),
    ("Gamma", "Γ"),
    ("Integral", "∫"),
    ("Intersection", "⋂"),
    ("InvisibleComma", "\u{2063}"),
    ("InvisiblePlus", "\u{2064}"),
    ("InvisibleTimes", "\u{2062}"),
    ("Iota", "Ι"),
    ("Kappa", "Κ"),
    ("Lambda", "Λ"),
    ("LeftArrow", "←"),
    ("LeftRightArrow", "↔"),
    ("MinusPlus", "∓"),
    ("Mu", "Μ"),
    ("NonBreakingSpace", "\u{a0}"),
    ("NotElement", "∉"),
    ("NotEqual", "≠"),
    ("Nu", "Ν"),
    ("Omega", "Ω"),
    ("Omicron", "Ο"),
    ("PartialD", "∂"),
    ("Phi", "Φ"),
    ("Pi", "Π"),
    ("PlusMinus", "±"),
    ("Prime", "″"),
    ("Product", "∏"),
    ("Proportional", "∝"),
    ("Psi", "Ψ"),
    ("Rho", "Ρ"),
    ("RightArrow", "→"),
    ("Sigma", "Σ"),
    ("Sqrt", "√"),
    ("Sum", "∑"),
    ("Tau", "Τ"),
    ("Therefore", "∴"),
    ("Theta", "Θ"),
    ("ThinSpace", "\u{2009}"),
    ("Tilde", "∼"),
    ("Union", "⋃"),
    ("Upsilon", "Υ"),
    ("Vert", "‖"),
    ("VerticalLine", "|"),
    ("Xi", "Ξ"),
    ("Zeta", "Ζ"),
    ("af", "\u{2061}"),
    ("alefsym", "ℵ"),
    ("aleph", "ℵ"),
    ("alpha", "α"),
    ("and", "∧"),
    ("ang", "∠"),
    ("angle", "∠"),
    ("ap", "≈"),
    ("approx", "≈"),
    ("asymp", "≈"),
    ("because", "∵"),
    ("beta", "β"),
    ("bigcap", "⋂"),
    ("bigcup", "⋃"),
    ("bull", "•"),
    ("cap", "∩"),
    ("cdot", "⋅"),
    ("chi", "χ"),
    ("cong", "≅"),
    ("copy", "©"),
    ("cup", "∪"),
    ("deg", "°"),
    ("delta", "δ"),
    ("div", "÷"),
    ("divide", "÷"),
    ("emsp", "\u{2003}"),
    ("ensp", "\u{2002}"),
    ("epsilon", "ε"),
    ("equiv", "≡"),
    ("eta", "η"),
    ("exist", "∃"),
    ("forall", "∀"),
    ("frac12", "½"),
    ("frac14", "¼"),
    ("frac34", "¾"),
    ("gamma", "γ"),
    ("ge", "≥"),
    ("geq", "≥"),
    ("harr", "↔"),
    ("hbar", "ℏ"),
    ("hellip", "…"),
    ("hslash", "ℏ"),
    ("ic", "\u{2063}"),
    ("in", "∈"),
    ("infin", "∞"),
    ("infty", "∞"),
    ("int", "∫"),
    ("iota", "ι"),
    ("isin", "∈"),
    ("it", "\u{2062}"),
    ("kappa", "κ"),
    ("lambda", "λ"),
    ("lang", "⟨"),
    ("langle", "⟨"),
    ("larr", "←"),
    ("lceil", "⌈"),
    ("ldquo", "“"),
    ("le", "≤"),
    ("leq", "≤"),
    ("lfloor", "⌊"),
    ("lsquo", "‘"),
    ("mdash", "—"),
    ("micro", "µ"),
    ("middot", "·"),
    ("minus", "−"),
    ("mnplus", "∓"),
    ("mu", "μ"),
    ("nabla", "∇"),
    ("nbsp", "\u{a0}"),
    ("ndash", "–"),
    ("ne", "≠"),
    ("not", "¬"),
    ("notin", "∉"),
    ("nu", "ν"),
    ("oint", "∮"),
    ("omega", "ω"),
    ("omicron", "ο"),
    ("oplus", "⊕"),
    ("or", "∨"),
    ("otimes", "⊗"),
    ("partial", "∂"),
    ("perp", "⊥"),
    ("phi", "φ"),
    ("pi", "π"),
    ("piv", "ϖ"),
    ("plusmn", "±"),
    ("prime", "′"),
    ("prod", "∏"),
    ("prop", "∝"),
    ("psi", "ψ"),
    ("rArr", "⇒"),
    ("radic", "√"),
    ("rang", "⟩"),
    ("rangle", "⟩"),
    ("rarr", "→"),
    ("rceil", "⌉"),
    ("rdquo", "”"),
    ("reg", "®"),
    ("rfloor", "⌋"),
    ("rho", "ρ"),
    ("rsquo", "’"),
    ("sdot", "⋅"),
    ("shy", "\u{ad}"),
    ("sigma", "σ"),
    ("sigmaf", "ς"),
    ("sim", "∼"),
    ("sub", "⊂"),
    ("sube", "⊆"),
    ("subset", "⊂"),
    ("subseteq", "⊆"),
    ("sum", "∑"),
    ("sup", "⊃"),
    ("sup1", "¹"),
    ("sup2", "²"),
    ("sup3", "³"),
    ("supe", "⊇"),
    ("supset", "⊃"),
    ("supseteq", "⊇"),
    ("tau", "τ"),
    ("there4", "∴"),
    ("theta", "θ"),
    ("thetasym", "ϑ"),
    ("thinsp", "\u{2009}"),
    ("times", "×"),
    ("trade", "™"),
    ("upsilon", "υ"),
    ("varphi", "ϕ"),
    ("varpi", "ϖ"),
    ("varsigma", "ς"),
    ("vartheta", "ϑ"),
    ("vee", "∨"),
    ("vert", "|"),
    ("wedge", "∧"),
    ("xi", "ξ"),
    ("zeta", "ζ"),
];
