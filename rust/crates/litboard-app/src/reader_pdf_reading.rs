//! 按文献及 PDF 附件累计可见阅读时间。

use crate::actions_library::now_millis;
use crate::state::AppState;
use crate::tools_bridge::LoadedReaderDoc;
use litboard_types::PaperId;
use std::cell::Cell;
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

const READING_THRESHOLD: Duration = Duration::from_secs(600);
const FOREGROUND_SAMPLE: Duration = Duration::from_secs(2);
const MAX_SAMPLE_GAP: Duration = Duration::from_secs(3);

#[derive(Clone, PartialEq, Eq, Hash)]
struct ReadingAttachment {
    paper: PaperId,
    attachment: String,
}

#[derive(Default)]
pub(crate) struct PdfReadingClock {
    elapsed: HashMap<ReadingAttachment, Duration>,
    active: Option<(ReadingAttachment, Instant)>,
    last_frame: Option<Instant>,
    paper_index: Cell<usize>,
    #[cfg(test)]
    paper_scans: Cell<usize>,
}

impl PdfReadingClock {
    /// 暂停并保留这段可见阅读时间。
    fn pause(&mut self, now: Instant) {
        if let Some((key, start)) = self.active.take() {
            *self.elapsed.entry(key).or_default() += now.saturating_duration_since(start);
        }
    }

    /// 关闭时截断窗口缺帧期间的时间。
    pub(crate) fn pause_when_hidden(&mut self, now: Instant) {
        let end = self.last_frame.filter(|&last| now.saturating_duration_since(last) > MAX_SAMPLE_GAP).unwrap_or(now);
        self.pause(end);
    }

    /// 切换目标后计算剩余阅读时间。
    fn sample(&mut self, now: Instant, target: Option<&ReadingAttachment>) -> Option<Duration> {
        if self.active.as_ref().map(|(key, _)| key) != target {
            self.pause(now);
            self.active = target.cloned().map(|key| (key, now));
        }
        let (key, start) = self.active.as_ref()?;
        let total = self.elapsed.get(key).copied().unwrap_or_default() + now.saturating_duration_since(*start);
        Some(READING_THRESHOLD.saturating_sub(total))
    }

    /// 手工编辑后重新累计本篇阅读时间。
    pub(crate) fn clear_paper(&mut self, paper_id: &PaperId) {
        if self.active.as_ref().is_some_and(|(key, _)| &key.paper == paper_id) { self.active = None; }
        self.elapsed.retain(|key, _| &key.paper != paper_id);
    }
}

impl AppState {
    /// 每次核对位置，仅失配时重查。
    fn reading_paper(&self, id: &PaperId) -> Option<&litboard_model::PaperSnapshot> {
        let papers = &self.workspace_ref().papers;
        let clock = &self.pdf_reading;
        if let Some(paper) = papers.get(clock.paper_index.get()).filter(|paper| &paper.id == id) {
            return Some(paper);
        }
        #[cfg(test)]
        clock.paper_scans.set(clock.paper_scans.get() + 1);
        let index = papers.iter().position(|paper| &paper.id == id)?;
        clock.paper_index.set(index);
        papers.get(index)
    }

    /// 只为加载完成且仍关联的未读 PDF 计时。
    fn current_reading_attachment(&self) -> Option<ReadingAttachment> {
        if self.view.settings_open || self.view.close_confirm_open { return None; }
        let id = self.active_pdf_tab()?;
        let tab = self.view.reader_tabs.iter().find(|t| t.id == id && t.page_count > 0 && !t.attachment_id.is_empty())?;
        let LoadedReaderDoc::Pdf(_, path) = self.open_docs.get(id)? else { return None };
        let paper = self.reading_paper(&tab.paper_id).filter(|p| p.deleted_at.is_none() && p.status == "unread")?;
        let attachment = paper.attachments.iter().find(|a| a.id.as_str() == tab.attachment_id && a.kind == "pdf")?;
        if path.as_ref().is_some_and(|p| p != Path::new(&attachment.path)) { return None; }
        Some(ReadingAttachment { paper: tab.paper_id.clone(), attachment: tab.attachment_id.clone() })
    }

    /// 窗口缺少界面帧时冻结上次确认进度。
    pub(crate) fn poll_pdf_reading_frame(&mut self, now: Instant, foreground: bool) -> Option<Duration> {
        if let Some(last) = self.pdf_reading.last_frame.replace(now)
            && now.saturating_duration_since(last) > MAX_SAMPLE_GAP
        {
            self.pdf_reading.pause(last);
        }
        self.poll_pdf_reading(now, foreground).map(|delay| delay.min(FOREGROUND_SAMPLE))
    }

    /// 更新计时并在阈值处确认当前附件。
    fn poll_pdf_reading(&mut self, now: Instant, visible: bool) -> Option<Duration> {
        let active = visible.then(|| self.current_reading_attachment()).flatten();
        let delay = self.pdf_reading.sample(now, active.as_ref())?;
        if !delay.is_zero() { return Some(delay); }
        let active = active?;
        self.pdf_reading.clear_paper(&active.paper);
        self.promote_pdf_reading(&active);
        None
    }

    /// 仅持久化自动在读状态。
    fn promote_pdf_reading(&mut self, active: &ReadingAttachment) {
        if let Some(service) = &mut self.library {
            match service.mark_pdf_reading(active.paper.as_str(), &active.attachment, now_millis()) {
                Ok(true) => self.rebuild_projection(),
                Ok(false) => (),
                Err(error) => { self.report_library_error("自动更新阅读状态", error); }
            }
        } else if let Some(paper) = self.memory_ws.papers.iter_mut().find(|p| p.id == active.paper && p.status == "unread") {
            paper.status = "reading".into();
            paper.updated_at = now_millis();
            self.rebuild_projection();
        }
    }
}

#[cfg(test)]
#[path = "reader_pdf_reading_tests.rs"]
mod tests;
