//! Word 文件对话框的目标快照与副本状态。

use super::LiveWordService;
use super::zotero::ConversionReport;
use std::path::{Path, PathBuf};

/// Word 原生文件选择请求。
#[derive(Debug)]
pub enum WordFileDialog {
    /// 选择需要转换的源 DOCX。
    ZoteroSource,
    /// 选择副本路径与文件格式。
    CopyTarget {
        /// 建议保存目录。
        directory: Option<PathBuf>,
        /// 建议文件名。
        name: String,
        /// 与源文档兼容的扩展名。
        extension: String,
    },
}

pub(crate) enum PendingWordCopy {
    ZoteroSource,
    Zotero(PathBuf),
    Unlink(String),
}

impl PendingWordCopy {
    /// 生成带来源目录的副本选择请求。
    pub(crate) fn target_dialog(&self) -> WordFileDialog {
        let (source, suffix, extension) = match self {
            Self::ZoteroSource => return WordFileDialog::ZoteroSource,
            Self::Zotero(path) => (path.as_path(), "litboard", "docx"),
            Self::Unlink(id) => {
                let path = Path::new(id);
                (path, "unlinked", path.extension().and_then(|s| s.to_str()).unwrap_or("docx"))
            }
        };
        let stem = source.file_stem().unwrap_or_default().to_string_lossy();
        WordFileDialog::CopyTarget {
            directory: source.parent().filter(|p| p.is_absolute()).map(Path::to_path_buf),
            name: format!("{stem}_{suffix}.{extension}"),
            extension: extension.to_owned(),
        }
    }
}

impl LiveWordService {
    /// 发起 Word 源文件选择。
    pub(crate) fn begin_zotero_selection(&mut self) -> WordFileDialog {
        self.pending_copy = Some(PendingWordCopy::ZoteroSource);
        WordFileDialog::ZoteroSource
    }

    /// 确认源选择回传仍属于当前请求。
    pub(crate) fn finish_zotero_selection(&mut self, path: Option<PathBuf>) -> Option<WordFileDialog> {
        if !matches!(&self.pending_copy, Some(PendingWordCopy::ZoteroSource)) { return None; }
        self.pending_copy = path.map(PendingWordCopy::Zotero);
        self.pending_copy.as_ref().map(PendingWordCopy::target_dialog)
    }

    /// 解除关联并确认副本路径。
    pub(crate) fn unlink_copy_to(&mut self, document_id: &str, target: &Path) -> Result<String, String> {
        if !target.is_absolute() { return self.fail("请选择有效的本地副本保存路径。"); }
        let result = self.transport.unlink_to(document_id, target);
        let response = self.check_response(result)?;
        if response.result.trim().is_empty() || response.result.eq_ignore_ascii_case(document_id) {
            return self.fail("Word 未确认副本保存路径，请检查目标及目录权限。");
        }
        let msg = format!("已解除引文关联并保存副本：{}", response.result);
        self.set_ok(msg.clone());
        Ok(msg)
    }
}

/// 汇报转换数量并列出未匹配键。
pub(super) fn conversion_status(path: &Path, report: ConversionReport) -> String {
    let mut msg = format!("已转换 {} 处 Zotero 引文域，保留 {} 处未匹配引文。副本：{}", report.converted, report.unmatched, path.display());
    if !report.missing_keys.is_empty() {
        let keys = report.missing_keys.iter().take(10).map(String::as_str).collect::<Vec<_>>().join("、");
        msg.push_str(&format!("。无法匹配的 Zotero 键：{keys}"));
        if report.missing_keys.len() > 10 { msg.push_str(&format!("（共 {} 个）", report.missing_keys.len())); }
    }
    msg
}
