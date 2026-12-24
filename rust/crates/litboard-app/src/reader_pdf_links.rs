//! 只处理活动 PDF 标签中已登记的单次点击。

use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::LoadedReaderDoc;
use litboard_ui::reader_types::ReaderLinkTarget;

impl AppState {
    /// 重新核对活动标签、文档和链接索引。
    pub(super) fn follow_pdf_link(&mut self, id: &str, page: usize, index: usize, fx: &mut DispatchEffects) {
        if self.active_pdf_tab() != Some(id) || self.view.settings_open || self.view.close_confirm_open { return; }
        let Some(LoadedReaderDoc::Pdf(_, _)) = self.open_docs.get(id) else { return };
        let Some(tab) = self.view.reader_tabs.iter().find(|t| t.id == id && t.bitmap_mode) else { return };
        let Some(link) = tab.pdf_pages.get(&page).and_then(|p| p.links.get(index)) else { return };
        match link.target.clone() {
            ReaderLinkTarget::Page(page, xy) if page < tab.page_count => {
                self.reader_jump_page(id, page + 1);
                if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == id) {
                    tab.pending_pdf_link = Some((page, xy));
                }
            }
            ReaderLinkTarget::Web(url) if litboard_pdf_sys::safe_web_url(&url) => {
                let result = if let Some(hook) = self.external_open_hook.as_ref() {
                    hook(std::path::Path::new(&url))
                } else { litboard_platform::open_external_url(&url).map_err(|e| e.to_string()) };
                if let Err(error) = result { fx.toast = Some(format!("无法打开网页：{error}")); }
            }
            _ => (),
        }
    }
}
