//! 仅从 Chromium 的 LitBoard 本地来源读取核实过的界面取值。

use rusty_leveldb::{DB, LdbIterator};
use serde_json::Value;
use std::collections::BTreeMap;

const MAX_VALUE: usize = 512 * 1024;
const ORIGIN_PREFIX: &[u8] = b"_file://\0\x01";

/// 旧界面偏好中存在且通过校验的值。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct LegacyUiPreferences {
    /// 迁移后可用的主题 ID。
    pub theme: Option<String>,
    /// 字号百分比。
    pub font_scale_pct: Option<u16>,
    /// PDF 筛选快捷键。
    pub pdf_only_shortcut: Option<String>,
    /// BibTeX 键查询快捷键。
    pub bibkey_shortcut: Option<String>,
    /// 左侧面板宽度。
    pub left_pane_width: Option<u16>,
    /// 右侧面板宽度。
    pub right_pane_width: Option<u16>,
    /// 左侧面板折叠状态。
    pub left_sidebar_collapsed: Option<bool>,
    /// 右侧面板折叠状态。
    pub right_sidebar_collapsed: Option<bool>,
    /// PDF 查找区分大小写。
    pub pdf_find_case_sensitive: Option<bool>,
    /// PDF 查找全字匹配。
    pub pdf_find_whole_word: Option<bool>,
    /// 旧版已知的文献表格列。
    pub table_columns: BTreeMap<&'static str, LegacyTableColumn>,
}

/// 旧表格列已存储的可见性和像素宽度。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct LegacyTableColumn {
    /// 是否显示。
    pub visible: Option<bool>,
    /// 像素宽度。
    pub width: Option<u16>,
}

/// 确认已支持的 Chromium 本地存储版本。
pub(super) fn validate_version(db: &mut DB) -> Result<(), String> {
    if lookup(db, b"VERSION")?.as_deref() != Some(b"1") {
        return Err("无法确认 Chromium 本地存储版本".into());
    }
    Ok(())
}

/// 读取固定白名单并校验每项取值。
pub(super) fn preferences(db: &mut DB) -> Result<LegacyUiPreferences, String> {
    let panes = json_pref(db, "litboard.paneSizes")?;
    let shortcuts = json_pref(db, "litboard.shortcuts.v1")?;
    let font = text(db, "litboard.fontScale")?.and_then(|s| s.parse::<f64>().ok());
    Ok(LegacyUiPreferences {
        theme: text(db, "litboard.theme")?.as_deref().and_then(theme),
        font_scale_pct: font.filter(|n| (0.8..=1.3).contains(n)).map(|n| (n * 10.0).round() as u16 * 10),
        pdf_only_shortcut: shortcut(&shortcuts["pdfOnly"]),
        bibkey_shortcut: shortcut(&shortcuts["bibkey"]),
        left_pane_width: width(&panes["left"], 160, 360),
        right_pane_width: width(&panes["right"], 300, 800),
        left_sidebar_collapsed: collapsed(db, "litboard.leftSidebarCollapsed.v1")?,
        right_sidebar_collapsed: collapsed(db, "litboard.rightSidebarCollapsed.v1")?,
        pdf_find_case_sensitive: bit_pref(db, "litboard.pdfSearchCase")?,
        pdf_find_whole_word: bit_pref(db, "litboard.pdfSearchWord")?,
        table_columns: columns(&json_pref(db, "litboard.tableColumns")?),
    })
}

/// 读取旧版字符串开关。
fn bit_pref(db: &mut DB, key: &str) -> Result<Option<bool>, String> {
    Ok(match text(db, key)?.as_deref() {
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => None,
    })
}

/// 只读现行值，并核对同一快照的键状态。
pub(super) fn lookup(db: &mut DB, key: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let snapshot = db.get_snapshot();
        let direct = db.get_at(&snapshot, key)?;
        let mut iter = db.new_iter_at(snapshot)?;
        iter.seek(key);
        let exact = iter.current().filter(|(found, _)| found.as_ref() == key).map(|(_, value)| value);
        Ok::<_, rusty_leveldb::Status>((direct, exact))
    })).map_err(|_| "旧浏览器存储读取失败")?.map_err(|e| e.to_string())?;
    if result.0 != result.1 { return Err("旧浏览器存储无法确定唯一现行值".into()); }
    if result.0.as_ref().is_some_and(|value| value.len() > MAX_VALUE) { return Err("旧浏览器取值超过迁移上限".into()); }
    Ok(result.0.map(|value| value.to_vec()))
}

/// 读取一个由调用方固定的 LitBoard 本地键。
pub(super) fn text(db: &mut DB, key: &str) -> Result<Option<String>, String> {
    let full_key = [ORIGIN_PREFIX, key.as_bytes()].concat();
    lookup(db, &full_key)?.as_deref().map(decode_text).transpose()
}

/// 解码 Latin-1 与 UTF-16LE 字符串。
fn decode_text(raw: &[u8]) -> Result<String, String> {
    match raw.split_first() {
        Some((1, data)) => Ok(data.iter().copied().map(char::from).collect()),
        Some((0, data)) => {
            let (units, tail) = data.as_chunks::<2>();
            if !tail.is_empty() { return Err("旧浏览器存储的 UTF-16 字符串被截断".into()); }
            let units: Vec<_> = units.iter().copied().map(u16::from_le_bytes).collect();
            String::from_utf16(&units).map_err(|_| "旧浏览器存储的 UTF-16 字符串无效".into())
        }
        _ => Err("旧浏览器存储的字符串编码不受支持".into()),
    }
}

/// 将旧主题名限定为已知枚举。
fn theme(value: &str) -> Option<String> {
    let id = match value {
        "light" => "light-github",
        "dark" => "dark-catppuccin",
        "nord" => "dark-nord",
        "auto" | "light-github" | "light-catppuccin" | "light-solarized" | "light-onelight"
        | "light-gruvbox" | "dark-catppuccin" | "dark-dracula" | "dark-tokyonight"
        | "dark-nord" | "dark-onedark" => value,
        _ => return None,
    };
    Some(id.to_owned())
}

/// 只接受旧版已知快捷键和修饰符。
fn shortcut(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    let mut parts = text.rsplit('+');
    let key = parts.next()?;
    if !(key.chars().count() == 1 && key.chars().all(|c| c.is_alphanumeric())
        || matches!(key, "space" | "escape" | "enter" | "tab" | "backspace" | "delete" | "insert"
            | "arrowup" | "arrowdown" | "arrowleft" | "arrowright" | "home" | "end" | "pageup" | "pagedown")
        || key.strip_prefix('f').and_then(|s| s.parse::<u8>().ok()).is_some_and(|n| (1..=24).contains(&n))) {
        return None;
    }
    let mut prior = 4;
    for modifier in parts {
        let order = ["ctrl", "meta", "alt", "shift"].iter().position(|m| *m == modifier)?;
        if order >= prior { return None; }
        prior = order;
    }
    Some(text.to_owned())
}

/// 读取结构化偏好，丢弃无效的单项。
fn json_pref(db: &mut DB, key: &str) -> Result<Value, String> {
    Ok(text(db, key)?.and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default())
}

/// 读取确定的旧版面板折叠状态。
fn collapsed(db: &mut DB, key: &str) -> Result<Option<bool>, String> {
    Ok(match text(db, key)?.as_deref() { Some("1") => Some(true), Some("0") => Some(false), _ => None })
}

/// 按旧版范围限定面板或表格宽度。
fn width(value: &Value, min: u16, max: u16) -> Option<u16> {
    let n = value.as_f64().or_else(|| value.as_str()?.parse().ok())?;
    (n.is_finite() && n > 0.0).then_some(n.round().clamp(f64::from(min), f64::from(max)) as u16)
}

/// 只返回确知的表格列与字段。
fn columns(value: &Value) -> BTreeMap<&'static str, LegacyTableColumn> {
    ["attachment", "title", "status", "authors", "year", "venue", "rank", "rating", "tags", "addedAt", "updatedAt", "doi"]
        .into_iter().filter_map(|key| {
            let col = value.get(key)?.as_object()?;
            let fixed = matches!(key, "attachment" | "title");
            let visible = col.get("visible").and_then(Value::as_bool).map(|v| v || fixed);
            let (min, max) = match key { "attachment" => (38, 38), "title" => (180, 800), _ => (48, 800) };
            let width = col.get("width").and_then(|w| width(w, min, max));
            (visible.is_some() || width.is_some()).then_some((key, LegacyTableColumn { visible, width }))
        }).collect()
}
