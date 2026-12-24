//! 从详情新建目录并原子归入指定文献。

use super::now_millis;
use crate::state::{AppState, DispatchEffects};
use litboard_model::{FolderSnapshot, PaperSnapshot};
use litboard_types::PaperId;

impl AppState {
    /// 创建目录与文献归属只产生一个撤销项。
    pub(crate) fn handle_create_paper_folder(&mut self, id: &PaperId, name: &str, parent: &str, fx: &mut DispatchEffects) {
        let Some(paper) = self.find_paper_clone(id).filter(|paper| paper.deleted_at.is_none()) else {
            fx.toast = Some("文献已不存在或已进入回收站".into());
            return;
        };
        let folder = match self.build_folder(name, parent) {
            Ok(folder) => folder,
            Err(error) => { fx.toast = Some(error.into()); return; }
        };
        let name = folder.name.clone();
        if let Some(library) = &mut self.library {
            if let Err(error) = library.create_assigned_folder(folder, paper) {
                fx.toast = Some(self.report_library_error("创建目录并归入", error));
                return;
            }
            let (undo, redo) = library.history_flags();
            self.sync_undo_flags(undo, redo);
            self.rebuild_projection();
        } else {
            self.assign_new_memory_folder(folder, paper, fx);
        }
        fx.toast = Some(format!("已创建文件夹「{name}」并归入文献"));
    }

    /// 合成库沿用一次内存历史记录。
    fn assign_new_memory_folder(&mut self, folder: FolderSnapshot, mut paper: PaperSnapshot, fx: &mut DispatchEffects) {
        self.with_history_group("create_assigned_folder", |app| {
            paper.folder_ids.push(folder.id.clone());
            paper.updated_at = now_millis();
            app.memory_ws.folders.push(folder);
            app.upsert_paper_quiet(paper);
            app.commit_governance(fx);
        });
    }
}
