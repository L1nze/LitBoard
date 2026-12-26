//! PDF 路径迁移的无覆盖准备、回滚和历史回放。

use super::{Patch, Rows, WorkspaceService, merge_receipt_signatures};
use litboard_db::{DbError, WorkspaceDelta};
use litboard_model::{PaperSnapshot, normalize_paper};
use litboard_types::PaperId;
use std::fs;
use std::path::{Path, PathBuf};

/// 可校验和反向执行的单个 PDF 文件改名。
#[derive(Debug, Clone)]
pub struct PdfPathMove {
    /// 文献 ID。
    pub paper_id: PaperId,
    /// 附件 ID。
    pub attachment_id: String,
    /// 原路径。
    pub from: PathBuf,
    /// 新路径。
    pub to: PathBuf,
    /// 用户请求时观察到的文件内容指纹。
    pub digest: String,
}

impl PdfPathMove {
    /// 按相反方向构建撤销所需的文件移动。
    pub(super) fn reverse(&self) -> Self {
        Self { from: self.to.clone(), to: self.from.clone(), ..self.clone() }
    }
}

impl WorkspaceService {
    /// 同时提交实际改名的文献，并登记一次可回放的历史。
    pub fn rename_pdf_paths(&mut self, moves: Vec<PdfPathMove>, now: i64) -> Result<Option<String>, DbError> {
        if moves.is_empty() { return Ok(None); }
        if self.pdf_move_targets_dirty(&moves) {
            self.save_incremental()?.into_result()?;
        }
        let before = moves.iter().map(|operation| self.rename_source(operation)).collect::<Result<Vec<_>, _>>()?;
        let updated = before.iter().zip(&moves).map(|(paper, operation)| {
            update_paper_path(paper.clone(), operation, now)
        }).collect();
        let patch = Patch {
            papers: before.into_iter().map(|paper| (paper.id.to_string(), Some(paper))).collect(),
            pdf_moves: moves.iter().map(PdfPathMove::reverse).collect(),
            ..Default::default()
        };
        let warning = self.commit_pdf_moves(updated, &moves)?;
        patch.record("rename_pdf_paths", self);
        Ok(warning)
    }

    /// 再次核对主附件 ID 和旧路径。
    fn rename_source(&self, operation: &PdfPathMove) -> Result<PaperSnapshot, DbError> {
        self.workspace.papers.iter().find(|paper| paper.id == operation.paper_id && paper.deleted_at.is_none())
            .filter(|paper| paper.attachments.iter().find(|attachment| attachment.kind == "pdf")
                .is_some_and(|attachment| attachment.id.as_str() == operation.attachment_id
                    && Path::new(&attachment.path) == operation.from))
            .cloned().ok_or_else(|| io("主 PDF 已变化，请重新打开重命名窗口"))
    }

    /// 按当前文献回放路径，保留其余已更新字段。
    pub(super) fn replay_pdf_paths(&mut self, moves: &[PdfPathMove], expected: &Rows<PaperSnapshot>) -> Result<Option<String>, DbError> {
        if self.pdf_move_targets_dirty(moves) {
            self.save_incremental()?.into_result()?;
        }
        let papers = moves.iter().map(|operation| {
            let paper = self.rename_source(operation)?;
            let now = expected.iter().find(|(id, _)| id == operation.paper_id.as_str())
                .and_then(|(_, prior)| prior.as_ref()).map_or(paper.updated_at, |prior| prior.updated_at);
            Ok(update_paper_path(paper, operation, now))
        }).collect::<Result<_, DbError>>()?;
        self.commit_pdf_moves(papers, moves)
    }

    /// 检查本次改名涉及的文献或全库是否存在未提交改动。
    fn pdf_move_targets_dirty(&self, moves: &[PdfPathMove]) -> bool {
        self.dirty.full_dirty || moves.iter().any(|m| self.dirty.papers.contains(m.paper_id.as_str()))
    }

    /// 将文件和对应文献作为一次事务提交。
    fn commit_pdf_moves(&mut self, papers: Vec<PaperSnapshot>, moves: &[PdfPathMove]) -> Result<Option<String>, DbError> {
        let db = self.db.as_mut().ok_or_else(|| io("database handle closed"))?;
        let paths: Vec<_> = moves.iter().map(|operation| {
            (operation.from.as_path(), operation.to.as_path(), operation.paper_id.as_str(), operation.attachment_id.as_str())
        }).collect();
        let mut staged = StagedMoves::new(moves);
        staged.prepare()?;
        let delta = WorkspaceDelta { papers, ..Default::default() };
        let result = db.save_pdf_relinks(&delta, &self.base_signatures, &paths, || staged.verify());
        let receipt = staged.finish(result)?;
        let warning = db.with_pdf_path_lock(&paths, || staged.remove_sources()).err().map(|error| {
            format!("已保留无法安全清理的原文件：{error}")
        });
        for paper in delta.papers {
            self.dirty.papers.remove(paper.id.as_str());
            if let Some(current) = self.workspace.papers.iter_mut().find(|current| current.id == paper.id) {
                *current = paper;
            }
        }
        self.changes.capture(&receipt);
        merge_receipt_signatures(&mut self.base_signatures, &receipt);
        Ok(warning)
    }
}

/// 更新同一附件的路径与文件名投影。
fn update_paper_path(mut paper: PaperSnapshot, operation: &PdfPathMove, now: i64) -> PaperSnapshot {
    if let Some(attachment) = paper.attachments.iter_mut().find(|attachment| attachment.id.as_str() == operation.attachment_id) {
        attachment.path = operation.to.to_string_lossy().into_owned();
        attachment.file_name = operation.to.file_name().unwrap_or_default().to_string_lossy().into_owned();
    }
    paper.updated_at = now;
    normalize_paper(&mut paper);
    paper
}

struct StagedMoves<'a> {
    moves: &'a [PdfPathMove],
    linked: usize,
}

impl<'a> StagedMoves<'a> {
    /// 在修改数据库前记录待迁移的路径。
    fn new(moves: &'a [PdfPathMove]) -> Self {
        Self { moves, linked: 0 }
    }

    /// 创建不覆盖目标名称的恢复副本。
    fn prepare(&mut self) -> Result<(), DbError> {
        for operation in self.moves {
            let result = validate_source(operation).and_then(|()| {
                link_or_copy(&operation.from, &operation.to)
                    .map_err(|error| io(format!("无法安全准备新文件 {}：{error}", operation.to.display())))
            });
            if let Err(error) = result { return self.finish(Err(error)); }
            self.linked += 1;
        }
        Ok(())
    }

    /// 提交前确认所有源文件和副本仍有效。
    fn verify(&self) -> Result<(), DbError> {
        if self.moves.iter().all(same_content) { Ok(()) } else { Err(io("源文件或临时副本已变化")) }
    }

    /// 仅在新路径已经落盘时清理原文件名。
    fn remove_sources(&self) -> Result<(), DbError> {
        for operation in self.moves {
            if !same_content(operation) { return Err(io(format!("文件已变化：{}", operation.from.display()))); }
            fs::remove_file(&operation.from)
                .map_err(|error| io(format!("{}：{error}", operation.from.display())))?;
        }
        Ok(())
    }

    /// 失败时尝试恢复原状，并报告保留的副本。
    fn finish<T>(&mut self, result: Result<T, DbError>) -> Result<T, DbError> {
        let Err(error) = result else { return result };
        let mut kept = Vec::new();
        for operation in self.moves[..self.linked].iter().rev() {
            if !same_content(operation) || fs::remove_file(&operation.to).is_err() {
                kept.push(operation.to.display().to_string());
            }
        }
        if kept.is_empty() { Err(error) } else {
            Err(io(format!("{error}。请检查保留的恢复副本：{}", kept.join("、"))))
        }
    }
}

/// 防止目标离开源目录或借附件改写其它文件。
fn validate_source(operation: &PdfPathMove) -> Result<(), DbError> {
    if operation.from == operation.to || operation.from.parent() != operation.to.parent()
        || operation.from.file_name().is_none() || operation.to.file_name().is_none() {
        return Err(io("无效的 PDF 重命名路径"));
    }
    if !has_digest(&operation.from, &operation.digest) {
        return Err(io("源 PDF 不存在或内容已变化"));
    }
    Ok(())
}

/// 确认两个路径仍指向预期内容。
fn same_content(operation: &PdfPathMove) -> bool {
    has_digest(&operation.from, &operation.digest) && has_digest(&operation.to, &operation.digest)
}

/// 优先创建硬链接，其他文件系统使用排他复制。
fn link_or_copy(from: &Path, to: &Path) -> std::io::Result<()> {
    match fs::hard_link(from, to) {
        Ok(()) => return Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => return Err(error),
        Err(_) => {}
    }
    let mut input = fs::File::open(from)?;
    let mut output = fs::OpenOptions::new().write(true).create_new(true).open(to)?;
    let result = std::io::copy(&mut input, &mut output).and_then(|_| output.sync_all());
    drop(output);
    if result.is_err() { let _ = fs::remove_file(to); }
    result
}

/// 比对内容并拒绝目录和符号链接。
fn has_digest(path: &Path, expected: &str) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
        && litboard_assets::sha256_file(path).is_ok_and(|(digest, _)| digest.eq_ignore_ascii_case(expected))
}

/// 生成可呈现的文件或保存错误。
fn io(message: impl Into<String>) -> DbError { DbError::Io(message.into()) }
