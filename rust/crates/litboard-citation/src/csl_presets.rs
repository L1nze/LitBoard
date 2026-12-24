//! 保留内置样式原文并仅编译一次。

use crate::csl_xml::{CslStyle, parse_resource};
use hayagriva::citationberg::{Locale, LocaleFile};
use std::sync::OnceLock;

struct Preset {
    key: &'static str,
    xml: &'static str,
    compiled: OnceLock<Result<CslStyle, String>>,
}

macro_rules! presets {
    ($($key:literal),+ $(,)?) => {
        static PRESETS: [Preset; [$($key),+].len()] = [$(Preset {
            key: $key,
            xml: include_str!(concat!("../resources/csl/styles/", $key, ".csl")),
            compiled: OnceLock::new(),
        }),+];
    };
}

presets!(
    "china-national-standard-gb-t-7714-2015-numeric",
    "china-national-standard-gb-t-7714-2015-author-date",
    "apa",
    "elsevier-with-titles",
    "elsevier-vancouver",
    "modern-language-association",
    "nature",
    "ieee",
    "vancouver",
    "chicago-author-date",
    "chicago-notes-bibliography",
);

/// 解析并缓存指定内置样式，兼容旧短别名。
pub(crate) fn preset(kind: &str) -> Result<CslStyle, String> {
    let key = match kind {
        "gbt7714" => super::csl_compile::GB_NUMERIC,
        "mla" => "modern-language-association",
        key => key,
    };
    let preset = PRESETS.iter().find(|preset| preset.key == key)
        .ok_or_else(|| format!("不支持的内置 CSL 样式：{kind}"))?;
    preset.load()
}

/// 仅将逐字一致的 XML 作为已知资源处理。
pub(crate) fn by_xml(xml: &str) -> Option<Result<CslStyle, String>> {
    PRESETS.iter().find(|preset| preset.xml == xml).map(Preset::load)
}

impl Preset {
    /// 缓存单个资源的完整编译结果。
    fn load(&self) -> Result<CslStyle, String> {
        self.compiled.get_or_init(|| parse_resource(self.xml)).clone()
    }
}

/// 缓存原版中英文术语和日期规则。
pub(crate) fn locales() -> Result<&'static [Locale], String> {
    static LOCALES: OnceLock<Result<[Locale; 2], String>> = OnceLock::new();
    LOCALES.get_or_init(|| Ok([
        parse_locale(include_str!("../resources/csl/locales/en-US.xml"))?,
        parse_locale(include_str!("../resources/csl/locales/zh-CN.xml"))?,
    ])).as_ref().map(<[_; 2]>::as_slice).map_err(Clone::clone)
}

/// 加载已内嵌的单份语言资源。
fn parse_locale(xml: &str) -> Result<Locale, String> {
    LocaleFile::from_xml(xml).map(Into::into).map_err(|e| format!("CSL 语言资源无效：{e}"))
}
