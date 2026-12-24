//! 描述标签、分栏和窗口菜单的操作。

use crate::{LibraryLocation, TabDrop, WorkspaceTab};
use litboard_types::PaperId;

/// 工作区统一操作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceAction {
    #[doc = "按设置打开新的库标签。"]
    NewLibrary,
    #[doc = "复制库标签及其浏览位置。"]
    DuplicateLibrary(WorkspaceTab),
    #[doc = "打开指定文库位置。"]
    OpenLocation(LibraryLocation),
    #[doc = "在已有库标签导航至指定位置。"]
    NavigateLocation(LibraryLocation),
    #[doc = "在新窗口打开指定文库位置。"]
    OpenLocationInNewWindow(LibraryLocation),
    #[doc = "在新库标签打开当前检索。"]
    AdvancedSearchInNewTab,
    #[doc = "在新窗口打开当前检索。"]
    AdvancedSearchInNewWindow,
    #[doc = "选择已打开的标签。"]
    Select(WorkspaceTab),
    #[doc = "按库标签更新文献列表排序。"]
    SortLibrary(Option<cpui::Sort>),
    #[doc = "循环切换当前窗格的标签。"]
    Cycle(i32),
    #[doc = "关闭指定标签。"]
    Close(WorkspaceTab),
    #[doc = "关闭焦点标签。"]
    CloseFocused,
    #[doc = "关闭当前窗格其余未固定标签。"]
    CloseOthers(WorkspaceTab),
    #[doc = "关闭左侧的未固定标签。"]
    CloseLeft(WorkspaceTab),
    #[doc = "关闭右侧的未固定标签。"]
    CloseRight(WorkspaceTab),
    #[doc = "恢复最近关闭的标签。"]
    ReopenClosed,
    #[doc = "固定或取消固定标签。"]
    TogglePinned(WorkspaceTab),
    #[doc = "移动到指定窗格或边缘。"]
    Move {
        #[doc = "移动的标签。"] tab: WorkspaceTab,
        #[doc = "目标窗格。"] pane: u64,
        #[doc = "目标位置。"] drop: TabDrop,
    },
    #[doc = "拖出标签后交由窗口定位。"]
    DetachTab(WorkspaceTab),
    #[doc = "移动标签到新窗口。"]
    MoveToNewWindow(WorkspaceTab),
    #[doc = "移动标签到现有窗口。"]
    MoveToWindow {
        #[doc = "移动的标签。"] tab: WorkspaceTab,
        #[doc = "目标窗口。"] window: u64,
    },
    #[doc = "打开新的工作区窗口。"]
    NewWindow,
    #[doc = "关闭全部工作区并退出应用。"]
    QuitApplication,
    #[doc = "打开文献的主要阅读附件。"]
    OpenPaper(PaperId),
    #[doc = "批量打开文献。"]
    OpenPapers(Vec<PaperId>),
    #[doc = "在新窗口打开文献。"]
    OpenPaperInNewWindow(PaperId),
    #[doc = "打开指定附件。"]
    OpenReader {
        #[doc = "文献标识。"] paper_id: PaperId,
        #[doc = "附件标识。"] file_id: String,
    },
    #[doc = "在新窗口打开指定附件。"]
    OpenReaderInNewWindow {
        #[doc = "文献标识。"] paper_id: PaperId,
        #[doc = "附件标识。"] file_id: String,
    },
    #[doc = "打开独立笔记标签。"]
    OpenNote {
        #[doc = "所属文献，主题笔记为空。"] paper_id: Option<PaperId>,
        #[doc = "笔记标识。"] note_id: String,
    },
    #[doc = "在新窗口查看文献笔记。"]
    OpenNoteInNewWindow {
        #[doc = "所属文献，主题笔记为空。"] paper_id: Option<PaperId>,
        #[doc = "笔记标识。"] note_id: String,
    },
    #[doc = "保存指定笔记的草稿。"]
    SaveNote {
        #[doc = "所属文献，主题笔记为空。"] paper_id: Option<PaperId>,
        #[doc = "笔记标识。"] note_id: String,
    },
    #[doc = "明确放弃指定笔记的草稿。"]
    DiscardNoteDraft {
        #[doc = "所属文献，主题笔记为空。"] paper_id: Option<PaperId>,
        #[doc = "笔记标识。"] note_id: String,
    },
    #[doc = "将已明确拖入的文献追加为引文。"]
    DropPapersIntoNote {
        #[doc = "目标笔记的文献标识。"] paper_id: Option<PaperId>,
        #[doc = "笔记标识。"] note_id: String,
        #[doc = "拖入的文献。"] papers: Vec<PaperId>,
    },
}
