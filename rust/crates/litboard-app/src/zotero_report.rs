//! Zotero 核对报告及用户选定的 JSON 导出。

use crate::state::{AppState, DispatchEffects};
use litboard_integrations::{ZoteroCloudMigrationReport, ZoteroIssue};
use litboard_ui::settings_state::{ZoteroReportRow, ZoteroReportView};
use std::io::Write;
use std::path::Path;

/// 将Zotero操作统计和问题明细转换为报告视图。
pub(crate) fn report_view(operation: &str, status: &str, counts: Vec<(String, usize)>, issues: Vec<ZoteroIssue>) -> ZoteroReportView {
    let rows = issues.into_iter().map(|issue| ZoteroReportRow {
        category: issue.category, entity: issue.entity, key: issue.key, parent_key: issue.parent_key, detail: issue.detail,
    }).collect();
    ZoteroReportView { operation: operation.into(), status: status.into(), counts, rows }
}

impl AppState {
    /// 清空上一轮结果，避免失败或取消后误认作本轮成功报告。
    pub(crate) fn clear_zotero_report(&mut self) {
        self.view.settings.zotero_report = None;
        self.view.settings.zotero_report_open = false;
        self.view.settings.zotero_report_page = 0;
    }

    /// 发布本轮最终结果。
    pub(crate) fn publish_zotero_report(&mut self, report: ZoteroReportView) {
        self.view.settings.zotero_report = Some(report);
        self.view.settings.zotero_report_open = true;
        self.view.settings.zotero_report_page = 0;
    }

    /// 保存失败报告，禁止把未落库数据计为成功。
    pub(crate) fn fail_zotero_report(&mut self, operation: &str, detail: &str) {
        self.publish_zotero_report(report_view(operation, "failed", Vec::new(), vec![
            ZoteroIssue::new("failed", "operation", "", "", detail),
        ]));
    }

    /// 冻结用户当前选中的报告，再打开原生保存对话框。
    pub(crate) fn request_zotero_report_export(&mut self, fx: &mut DispatchEffects) {
        if self.zotero_cloud.pending_report_export.is_some() { return; }
        let Some(report) = self.view.settings.zotero_report.as_ref() else { return };
        self.zotero_cloud.pending_report_export = Some(report.clone());
        fx.settings_file_dialog = Some("zotero-report".into());
    }

    /// 保存对话框取消时不执行任何写入。
    pub fn finish_zotero_report_export(&mut self, path: Option<&Path>) -> DispatchEffects {
        let mut fx = DispatchEffects::default();
        let Some(report) = self.zotero_cloud.pending_report_export.take() else { return fx };
        let Some(path) = path else { return fx };
        let message = match save_report(path, &report) {
            Ok(()) => "Zotero 核对报告已保存".into(),
            Err(e) => format!("Zotero 报告保存失败：{e}"),
        };
        fx.toast = Some(message.clone());
        self.view.settings.zotero_status = message;
        fx
    }
}

/// 从实际数据库提交结果生成云迁移报告，区分下载与已恢复。
pub(super) fn cloud_report(mut report: ZoteroCloudMigrationReport, commit: Result<Option<String>, String>) -> (ZoteroReportView, String) {
    let (status, message, uncommitted) = match commit {
        Ok(index_error) => {
            for row in report.issues.iter_mut().filter(|row| row.category == "restored") { row.detail = "PDF 已恢复并提交本机库".into(); }
            let mut message = format_migration_summary(&report);
            if let Some(error) = index_error {
                report.issues.push(ZoteroIssue::new("failed", "fulltext", "", "", "PDF 已提交，全文索引写入失败"));
                message.push_str(&format!("；全文索引失败：{error}"));
            }
            let status = if report.rate_limited { "partial" } else if report.downloaded == 0 && report.failed > 0 { "failed" }
                else if report.issues.iter().any(|i| matches!(i.category.as_str(), "failed" | "missing" | "unconverted" | "not_migrated")) { "partial" } else { "completed" };
            (status, message, 0)
        }
        Err(error) => {
            for row in report.issues.iter_mut().filter(|row| row.category == "restored") {
                row.category = "not_committed".into(); row.detail = "已下载，未提交本机库".into();
            }
            report.issues.push(ZoteroIssue::new("failed", "operation", "", "", "迁移结果未能提交本机库"));
            let pending = std::mem::take(&mut report.downloaded);
            ("failed", format!("Zotero 云端迁移结果处理失败：{error}"), pending)
        }
    };
    let not_migrated = report.issues.iter().filter(|i| i.category == "not_migrated").count();
    let index_failed = report.issues.iter().filter(|i| i.category == "failed" && i.entity == "fulltext").count();
    let counts = vec![("downloaded".into(), report.downloaded), ("existing".into(), report.existing), ("missing".into(), report.missing),
        ("failed".into(), report.failed), ("not_committed".into(), uncommitted), ("not_migrated".into(), not_migrated), ("indexFailed".into(), index_failed)];
    (report_view("cloud-migration", status, counts, report.issues), message)
}

/// 生成云端迁移恢复、跳过和失败的数量摘要。
fn format_migration_summary(report: &ZoteroCloudMigrationReport) -> String {
    let skipped = report.existing + report.missing;
    let verb = if report.rate_limited { "已限流暂停" } else if report.downloaded == 0 && report.failed > 0 { "未恢复 PDF" } else { "完成" };
    format!("Zotero 云端迁移{verb}：成功恢复 {} 份 PDF，跳过 {} 份，失败 {} 份", report.downloaded, skipped, report.failed)
}

/// 将核对报告独占写入JSON文件，写入失败时清理。
fn save_report(path: &Path, report: &ZoteroReportView) -> Result<(), String> {
    if !path.extension().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("json")) {
        return Err("请选择 .json 文件".into());
    }
    let rows: Vec<_> = report.rows.iter().map(|row| serde_json::json!({
        "category": row.category, "entity": row.entity, "key": row.key, "parentKey": row.parent_key, "detail": row.detail,
    })).collect();
    let counts: std::collections::BTreeMap<_, _> = report.counts.iter().map(|(k, v)| (k, v)).collect();
    let bytes = serde_json::to_vec_pretty(&serde_json::json!({
        "version": 1, "operation": report.operation, "status": report.status, "counts": counts, "rows": rows,
    })).map_err(|e| e.to_string())?;
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| e.to_string())?;
    if let Err(e) = file.write_all(&bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(e.to_string());
    }
    Ok(())
}
