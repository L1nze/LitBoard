//! 快捷键输入、旧版组合键和内置占用检查。

use cpui::{Key, KeyCode, Shortcut};

/// 解析旧版加号及 CPUI 连字符格式。
pub fn parse_shortcut_spec(spec: &str) -> Option<Shortcut> {
    let mut parts = spec.trim().split(['+', '-']).map(str::trim).peekable();
    let mut modifiers = Vec::new();
    while let Some(part) = parts.next() {
        let part = part.to_ascii_lowercase();
        if parts.peek().is_none() {
            let key = match part.as_str() {
                "arrowup" => "up", "arrowdown" => "down", "arrowleft" => "left", "arrowright" => "right",
                "esc" => "escape", "return" => "enter", "del" => "delete", _ => &part,
            };
            if key.is_empty() || key.chars().any(char::is_control) { return None; }
            modifiers.push(key);
            return Shortcut::parse(&modifiers.join("-"));
        }
        let modifier = match part.as_str() {
            "control" | "ctrl" => "ctrl", "alt" => "alt", "shift" => "shift",
            "mod" | "cmd" | "command" | "meta" | "super" => "mod", _ => return None,
        };
        if modifiers.contains(&modifier) { return None; }
        modifiers.push(modifier);
    }
    None
}

/// 检查文献库及窗口已经使用的快捷键。
fn reserved(sc: Shortcut) -> bool {
    let key = sc.key;
    if matches!(key, KeyCode::Named(Key::F5 | Key::F11)) { return true; }
    if sc.mods.alt { return false; }
    if sc.mods.ctrl || sc.mods.cmd {
        return matches!(key, KeyCode::Named(Key::F4 | Key::Tab | Key::PageUp | Key::PageDown))
            || matches!(key, KeyCode::Char('z' | 'y' | 'a' | 'b' | 'f' | 'n' | 'o' | 'q' | 'r' | 't' | 'w' | ',' | ';' | '\\' | '1'..='9'))
                && (!sc.mods.shift || matches!(key, KeyCode::Char('z' | 't')));
    }
    matches!(key, KeyCode::Named(Key::Escape | Key::Enter | Key::Delete | Key::Up | Key::Down | Key::Left | Key::Right | Key::Tab)
        | KeyCode::Char('/' | '?' | 'j' | 'k' | 'x' | 's' | 'n' | 'e'))
}

/// 校验两项按键并将留空项恢复默认。
pub fn validate_shortcuts(pdf: &str, bib: &str) -> Result<(String, String), String> {
    let pdf = if pdf.trim().is_empty() { "Ctrl+Shift+P" } else { pdf.trim() };
    let bib = if bib.trim().is_empty() { "Ctrl+Shift+B" } else { bib.trim() };
    let invalid = "快捷键格式无效，请使用按键或 Ctrl+Shift+P 等组合键";
    let first = parse_shortcut_spec(pdf).ok_or(invalid)?;
    let second = parse_shortcut_spec(bib).ok_or(invalid)?;
    if reserved(first) || reserved(second) { return Err("该按键已用于内置快捷操作".into()); }
    if first == second { return Err("两项检索快捷键不能相同".into()); }
    Ok((pdf.to_owned(), bib.to_owned()))
}

/// 旧配置中冲突或不可用的按键单独回退。
pub fn safe_shortcuts(pdf: &str, bib: &str) -> (String, String) {
    let pdf = parse_shortcut_spec(pdf).filter(|&s| !reserved(s)).map_or("", |_| pdf);
    let bib = parse_shortcut_spec(bib).filter(|&s| !reserved(s)).map_or("", |_| bib);
    validate_shortcuts(pdf, bib).unwrap_or_else(|_| ("Ctrl+Shift+P".into(), "Ctrl+Shift+B".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 兼容旧组合键及常见无效输入。
    #[test]
    fn rejects_conflicting_shortcuts() {
        for value in ["j", "Escape", "ctrl+w", "ctrl+t", "ctrl+shift+t", "ctrl+;", "ctrl++p", "ctrl+ctrl+p", "invalid", "F11"] {
            assert!(validate_shortcuts(value, "b").is_err(), "{value}");
        }
        assert!(validate_shortcuts("Ctrl+Shift+P", "control-shift-p").is_err());
        assert!(validate_shortcuts("p", "b").is_ok());
        assert!(validate_shortcuts("alt+arrowleft", "ctrl+alt+q").is_ok());
    }
}
