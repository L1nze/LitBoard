//! 离线电子书夹具、离屏桌面和语音桩。

use cpui::{Context, Offscreen};
use litboard_app::{AppState, DispatchEffects, LitBoardApp, epub_ops::TtsBackend};
use litboard_library::WorkspaceService;
use litboard_reader_epub::{SampleEpubChapter, build_sample_epub};
use litboard_types::PaperId;
use litboard_ui::{UiAction, epub_reader::{EpubAction, EpubReaderViewState}};
use serde_json::json;
use std::path::Path;
use std::sync::Mutex;

pub const BROKEN: &str = "epubcfi(/6/2[first]!/4/998/1:0)";

/// 新建带两章和两个附件的库。
pub fn fixture() -> tempfile::TempDir {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(3).unwrap();
    let root = repo.join(".tmp/solFix20261224/evidence/epub");
    std::fs::create_dir_all(&root).unwrap();
    let tmp = tempfile::tempdir_in(root).unwrap();
    let file = tmp.path().join("book.epub");
    let other = tmp.path().join("other.epub");
    std::fs::write(&file, build_sample_epub("Book", &[chapter("first", 1), chapter("second", 2)])).unwrap();
    std::fs::write(&other, build_sample_epub("Other", &[chapter("first", 3), chapter("second", 4)])).unwrap();
    let data = json!({"papers":[{"id":"book","title":"Book","attachments":[
        {"id":"main","kind":"epub","path":file},{"id":"other","kind":"epub","path":other}],
        "pdfAnnotations":[{"id":"legacy","attachmentId":"main","type":"highlight","color":"#ffd400",
            "text":"Chapter 2 passage 18.","position":{"pageIndex":null,"cfi":BROKEN,
                "textAnchor":{"exact":"Chapter 2 passage 18."}},"createdAt":10,"updatedAt":10},
            {"id":"other-mark","attachmentId":"other","type":"highlight","color":"#ffd400",
            "text":"OTHERATTACHMENT","position":{"pageIndex":null,"cfi":"epubcfi(/6/2[first]!/4/2/1:0)"},"createdAt":10,"updatedAt":10}]}],
        "notes":[{"id":"one","paperId":"book","title":"First note","content":"FIRSTNOTEONLY","createdAt":1,"updatedAt":1},
            {"id":"two","paperId":"book","title":"Second note","content":"SECONDNCONLY","createdAt":2,"updatedAt":2}]});
    WorkspaceService::open(tmp.path(), tmp.path()).unwrap().replace_all(serde_json::from_value(data).unwrap()).unwrap();
    tmp
}

/// 构造正文足够多的电子书章节。
fn chapter(id: &str, index: usize) -> SampleEpubChapter {
    let body: String = (0..40).map(|i| format!("<p>Chapter {index} passage {i}. This is the test paragraph.</p>")).collect();
    SampleEpubChapter::new(id, id, &body, "")
}

/// 打开指定电子书附件。
pub fn open(state: &mut AppState, attachment_id: &str) -> String {
    state.dispatch(UiAction::OpenAttachment { paper_id: paper_id(), attachment_id: attachment_id.into() });
    state.view.active_tab_id.clone().unwrap()
}

/// 返回合成文献固定标识。
pub fn paper_id() -> PaperId { PaperId::new("book").unwrap() }

/// 分发指定电子书标签的动作。
pub fn action(state: &mut AppState, tab_id: &str, action: EpubAction) -> DispatchEffects {
    state.dispatch(UiAction::Epub { tab_id: tab_id.into(), action })
}

/// 读取已打开的电子书视图。
pub fn book<'a>(state: &'a AppState, tab: &str) -> &'a EpubReaderViewState {
    &state.view.reader_workbench.epub_views[tab]
}

pub struct Desktop {
    pub ctx: Context,
    surface: Offscreen,
    pub app: LitBoardApp,
}

impl Desktop {
    /// 创建仅在内存中绘制的桌面。
    pub fn new(root: &Path) -> Self {
        litboard_ui::install_translations();
        Self { ctx: Context::new(litboard_ui::litboard_light_theme()), surface: Offscreen::new(1500., 900., 1.).unwrap(),
            app: LitBoardApp::open_library(root, root).unwrap() }
    }

    /// 绘制一帧并处理动作。
    pub fn frame(&mut self) { self.ctx.frame(&mut self.surface, &mut self.app); }

    /// 消化布局和滚动回调。
    pub fn settle(&mut self) { for _ in 0..5 { self.frame(); } }

    /// 点击指定的离屏控件。
    pub fn click(&mut self, label: &str) {
        self.settle();
        let tree = self.ctx.accessibility();
        let bounds = tree.nodes.iter().filter(|(_, n)| n.label() == Some(label) || n.value() == Some(label)).filter_map(|(_, n)| n.bounds())
            .find(|b| b.x1 > b.x0 && b.y1 > b.y0).unwrap_or_else(|| panic!("missing widget {label}"));
        self.ctx.input.pointer = Some((((bounds.x0 + bounds.x1) / 2.) as f32, ((bounds.y0 + bounds.y1) / 2.) as f32));
        (self.ctx.input.down, self.ctx.input.pressed) = (true, true);
        self.frame();
        (self.ctx.input.down, self.ctx.input.pressed, self.ctx.input.released) = (false, false, true);
        self.frame();
        self.ctx.input.released = false;
    }

    /// 在正文区域滚动鼠标滚轮。
    pub fn scroll(&mut self, amount: f32) {
        self.ctx.input.pointer = Some((580., 440.));
        self.ctx.input.scroll = amount;
        self.frame();
        self.settle();
    }
}

#[derive(Default)]
pub struct Speech(pub Mutex<Vec<String>>);

impl TtsBackend for Speech {
    /// 记录实际交给朗读后端的句子。
    fn speak(&self, text: &str, _: u8) -> Result<(), String> { self.0.lock().unwrap().push(text.into()); Ok(()) }
    /// 假暂停。
    fn pause(&self) -> Result<(), String> { Ok(()) }
    /// 假继续。
    fn resume(&self) -> Result<(), String> { Ok(()) }
    /// 记录每次停止。
    fn stop(&self) -> Result<(), String> { self.0.lock().unwrap().push("STOP".into()); Ok(()) }
}
