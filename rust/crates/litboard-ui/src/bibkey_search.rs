//! 引用键查找与可点击的全库补全建议。
use crate::dialogs::sync_dialog_flag;
use crate::state::{UiAction, UiViewState};
use cpui::{IconName, Ui};
use std::collections::BTreeSet;

/// 统一处理空白、逗号和分号分隔的引用键。
fn parts(raw: &str) -> impl Iterator<Item = &str> {
    raw.split(|ch: char| ch.is_whitespace() || matches!(ch, ',' | '，' | ';' | '；')).filter(|s| !s.is_empty())
}

/// 展示全库建议并提交完整键列表。
pub(super) fn render(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.key("overlay-bibkey-search", |ui| {
        sync_dialog_flag(ui, "bibkey-search", state.gov.bibkey_search_open);
        ui.dialog("bibkey-search").title("按 bibkey 检索").children(|ui| {
            ui.column().w(440).gap(9).children(|ui| {
                ui.text("输入完整引用键，多个键用空格或逗号分隔。").text_sm().muted();
                let input = &mut state.gov.bibkey_input;
                let response = ui.text_input(input).placeholder("输入一个或多个 bibkey…").w_fill().small().response();
                ui.focus_on_open(&response);
                suggestions(ui, input, &state.gov.bibkey_choices);
                let keys: Vec<_> = parts(input).map(str::to_owned).collect();
                let cancel = ui.button("取消").ghost().small().clicked();
                let search = ui.button("检索").icon(IconName::Search).primary().small().disabled(keys.is_empty()).clicked();
                let submit = !keys.is_empty() && (search || response.submitted());
                if submit { actions.push(UiAction::SearchBibkeys(keys)); }
                if cancel || submit {
                    ui.close_dialog("bibkey-search");
                    state.gov.bibkey_search_open = false;
                }
            });
        });
        if ui.dialog_dismissed("bibkey-search") { state.gov.bibkey_search_open = false; }
    });
}

/// 可选建议只替换最后一个未完成的键。
fn suggestions(ui: &mut Ui<'_>, input: &mut String, choices: &[String]) {
    let start = input.rfind(|ch: char| ch.is_whitespace() || matches!(ch, ',' | '，' | ';' | '；'))
        .map_or(0, |index| index + input[index..].chars().next().unwrap().len_utf8());
    let prefix = input[start..].to_lowercase();
    let used: BTreeSet<_> = parts(&input[..start]).map(str::to_lowercase).collect();
    let options: Vec<_> = choices.iter().filter(|s| {
        let key = s.to_lowercase();
        key.starts_with(&prefix) && !used.contains(&key)
    }).take(6).collect();
    if options.is_empty() { return; }
    ui.flow().w_fill().gap(4).children(|ui| {
        for key in options {
            if ui.button(key).outline().small().clicked() {
                input.truncate(start);
                input.push_str(key);
                input.push_str(", ");
            }
        }
    });
}
