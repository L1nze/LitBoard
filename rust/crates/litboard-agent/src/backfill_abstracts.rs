//! 摘要回填按显式题录或本地轮转队列执行，保留真实来源及保存回执。

use crate::AgentError;
use litboard_net::CancelToken;
use litboard_research::{LiveDiscoveryClient, SharedResearchDb, abstract_store::AbstractTarget};
use serde_json::{Value, json};
use std::{collections::HashSet, time::{Duration, Instant}};

/// 执行显式选择或无 ID 的批量缺摘要扫描。
pub(super) fn execute(client: &LiveDiscoveryClient, db: &SharedResearchDb, args: &Value, cancel: &CancelToken) -> Result<Value,AgentError> {
    let ids = selected_ids(args)?;
    let limit = args.get("limit").map(batch_limit).transpose()?.unwrap_or(100);
    let mut batch = Batch {
        client, db, cancel, deadline: Instant::now() + Duration::from_secs(240),
        explicit: ids.is_some(),
        rate_limited: false, timed_out: false, attempted: 0, seen: HashSet::new(),
    };
    let (total, rows) = if let Some(ids) = ids {
        let rows = ids.iter().take(limit.min(10)).map(|id| batch.selected(id)).collect();
        (ids.len(), rows)
    } else if cancel.is_cancelled() {
        (0, Vec::new())
    } else {
        let pending = db.with_db_mut(|db| db.abstract_backfill_targets(limit))
            .map_err(|e| AgentError::PersistenceFailed(e.to_string()))?;
        let total = pending.len();
        let mut rows = Vec::new();
        for target in pending {
            if batch.stop_status().is_some() { break; }
            rows.push(batch.automatic(target));
        }
        (total, rows)
    };
    Ok(batch.receipt(total, rows))
}

struct Batch<'a> {
    client: &'a LiveDiscoveryClient,
    db: &'a SharedResearchDb,
    cancel: &'a CancelToken,
    deadline: Instant,
    explicit: bool,
    seen: HashSet<String>,
    rate_limited: bool,
    timed_out: bool,
    attempted: usize,
}

impl Batch<'_> {
    /// 停止派发请求并区分取消、限流和时间预算。
    fn stop_status(&mut self) -> Option<&'static str> {
        if self.cancel.is_cancelled() { return Some("cancelled"); }
        if self.rate_limited { return Some("rate_limited"); }
        self.timed_out |= Instant::now() >= self.deadline;
        self.timed_out.then_some("batch_timeout")
    }

    /// 显式项保留原始输入与跳过原因。
    fn selected(&mut self, input: &str) -> Value {
        let mut row = json!({"input":input});
        let status = if let Some(reason) = self.stop_status() { reason }
            else { match self.target(input) {
                Ok(target) => self.process(&target, &mut row),
                Err(reason) => reason,
            }};
        row["status"] = json!(status);
        row
    }

    /// 轮转记录在真正请求前登记，尚未访问的题录保留优先级。
    fn automatic(&mut self, target: AbstractTarget) -> Value {
        let mut row = json!({"workId":target.work_id()});
        let status = match self.db.with_db_mut(|db| db.mark_abstract_attempt(&target, self.cancel)) {
            Ok(true) => self.process(&target, &mut row),
            Ok(false) => "conflict",
            Err(_) if self.cancel.is_cancelled() => "cancelled",
            Err(_) => "write_failed",
        };
        row["status"] = json!(status);
        row
    }

    /// 核验缺摘要身份后取回摘要并按快照保存。
    fn process(&mut self, target: &AbstractTarget, row: &mut Value) -> &'static str {
        row["workId"] = json!(target.work_id());
        self.attempted += 1;
        let fetched = if self.explicit {
            self.client.fetch_missing_abstract(&target.doi, "", self.cancel, self.deadline)
        } else { self.client.fetch_open_abstract(&target.doi, self.cancel, self.deadline) };
        self.rate_limited |= fetched.rate_limited;
        self.timed_out |= fetched.timed_out;
        row["sources"] = json!(fetched.attempts);
        if fetched.cancelled { return "cancelled"; }
        if self.timed_out || Instant::now() >= self.deadline { self.timed_out = true; return "batch_timeout"; }
        let Some(found) = fetched.found else { return "fetch_failed"; };
        row["source"] = json!(found.source);
        self.save(target, &found.text, found.source)
    }

    /// 筛选存在、未重复且有 DOI 的缺摘要题录。
    fn target(&mut self, input: &str) -> Result<AbstractTarget, &'static str> {
        let target = self.db.with_db(|db| db.abstract_target(input, true, true)).map_err(|_| "read_failed")?.ok_or("work_not_found")?;
        let id = target.work_id().ok_or("work_not_found")?;
        if !self.seen.insert(id.to_owned()) { return Err("duplicate"); }
        if target.has_abstract() { return Err("preserved"); }
        if target.doi.is_empty() { return Err("missing_doi"); }
        Ok(target)
    }

    /// 保存摘要时保留并发更新和已存在的原文。
    fn save(&self, target: &AbstractTarget, text: &str, source: &str) -> &'static str {
        match self.db.with_db_mut(|db| db.store_abstract(target, text, source, false, self.cancel)) {
            Ok(saved) if saved.updated > 0 => "updated",
            Ok(_) => "conflict",
            Err(_) if self.cancel.is_cancelled() => "cancelled",
            Err(_) => "write_failed",
        }
    }

    /// 汇总全部执行结果，同时限制逐项结果的占用。
    fn receipt(&self, total: usize, rows: Vec<Value>) -> Value {
        let status_count = |states: &[&str]| rows.iter().filter(|r| r["status"].as_str().is_some_and(|s| states.contains(&s))).count();
        let updated = status_count(&["updated"]);
        let failed = status_count(&["fetch_failed", "read_failed", "write_failed"]);
        let skipped = status_count(&["work_not_found", "missing_doi", "preserved", "duplicate", "conflict"]);
        let reason = if self.cancel.is_cancelled() { "cancelled" } else if self.rate_limited { "rate_limited" }
            else if self.timed_out { "batch_timeout" } else { "" };
        let mut out = json!({"updated":updated,"done":updated+failed+skipped,"total":total,"stopped":!reason.is_empty(),"reason":reason,
            "updatedCount":updated,"updatedIds":[],"attemptedCount":self.attempted,"failedCount":failed,"skippedCount":skipped,
            "omittedCount":total.saturating_sub(rows.len()),"rateLimited":self.rate_limited,"cancelled":self.cancel.is_cancelled(),
            "timedOut":self.timed_out,"results":[],"omittedResults":rows.len(),"omittedUpdatedIds":updated});
        include_rows(&mut out, rows);
        out
    }
}

/// 预算内一起展示逐项明细和已更新的标识。
fn include_rows(out: &mut Value, rows: Vec<Value>) {
    let mut used = out.to_string().chars().count();
    for row in rows {
        let updated = row["status"] == "updated";
        let size = row.to_string().chars().count() + 1 + if updated { row["workId"].to_string().chars().count() + 1 } else { 0 };
        if used + size > 11_400 { break; }
        used += size;
        if updated {
            out["updatedIds"].as_array_mut().expect("array").push(row["workId"].clone());
            out["omittedUpdatedIds"] = json!(out["omittedUpdatedIds"].as_u64().unwrap_or(0) - 1);
        }
        out["results"].as_array_mut().expect("array").push(row);
        out["omittedResults"] = json!(out["omittedResults"].as_u64().unwrap_or(0) - 1);
    }
}

/// 无 ID 时兼容旧版每批上限。
fn batch_limit(value: &Value) -> Result<usize,AgentError> {
    value.as_u64().filter(|n| *n > 0).map(|n| n.min(300) as usize)
        .ok_or_else(|| AgentError::InvalidInput("limit 必须为正整数".into()))
}

/// 校验显式选项并允许省略 ID 走本库轮转。
fn selected_ids(args: &Value) -> Result<Option<Vec<&str>>,AgentError> {
    let Some(value) = args.get("workIds") else { return Ok(None); };
    let ids = value.as_array().filter(|ids| !ids.is_empty() && ids.len() <= 100)
        .ok_or_else(|| AgentError::InvalidInput("workIds 必须为 1 至 100 项文献 ID 数组，每次最多尝试 10 项".into()))?;
    ids.iter().map(|value| value.as_str().map(str::trim)
        .filter(|id| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control))
        .ok_or_else(|| AgentError::InvalidInput("workIds 包含无效 ID".into()))).collect::<Result<Vec<_>,_>>().map(Some)
}
