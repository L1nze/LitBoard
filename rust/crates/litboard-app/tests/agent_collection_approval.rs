//! Collector 审批通过真实 SSE 与临时 SQLite 核验目标冻结和持久化。
use litboard_agent::{ApiDialect, SessionStore};
use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_model::WorkspaceSnapshot;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_research::ResearchWork;
use litboard_ui::{AgentAction, AgentApprovalView, SettingsAction, UiAction};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

const WORK_IDS: [&str; 3] = ["W123456", "W123457", "W123458"];
const SOURCE: &str = "审批来源会话";

struct Fixture {
    dir: tempfile::TempDir,
    app: AppState,
    store: SessionStore,
    sid: String,
}

impl Fixture {
    /// 使用独立主库、调研库、设置和会话目录。
    fn new(mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut svc = WorkspaceService::open(dir.path(), dir.path()).unwrap();
        svc.replace_all(serde_json::from_value(json!({
            "folders":[{"id":"a","name":"甲目录"},{"id":"b","name":"乙目录"},{"id":"c","name":"待删除目录"}],
            "papers":[{"id":"existing","title":"Existing","doi":"10.1000/collector-0"}]
        })).unwrap()).unwrap();
        drop(svc);
        let store = SessionStore::at_workspace_root(dir.path());
        let (entry, _) = store.create(SOURCE, "mock").unwrap();
        let mut app = AppState::open_library(dir.path(), dir.path()).unwrap();
        let works: Vec<_> = WORK_IDS.iter().enumerate().map(|(i, id)| ResearchWork {
            id: (*id).into(), title: format!("Collector work {i}"), doi: format!("10.1000/collector-{i}"), ..Default::default()
        }).collect();
        app.research_db.as_ref().unwrap().with_db_mut(|db| db.upsert_works(&works)).unwrap();
        app.dispatch(UiAction::SelectAgentSession(entry.id.clone()));
        app.view.settings.permission_mode = mode.into();
        app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
        app.dispatch(UiAction::SelectFolder(Some("a".into())));
        Self { dir, app, store, sid: entry.id }
    }

    /// 重新打开真实 SQLite 检查已提交状态。
    fn saved(&self) -> WorkspaceSnapshot {
        WorkspaceService::open(self.dir.path(), self.dir.path()).unwrap().workspace().clone()
    }

    /// 登记合成 PDF，后续工具必须按来源会话验证附件。
    fn session_files(&self) -> Vec<Value> {
        WORK_IDS.iter().enumerate().map(|(i, work)| {
            let title = format!("Collector work {i}");
            let bytes = build_sample_pdf(&title, &[SamplePageSpec::new(595.0, 842.0, &[title.as_str()])], &[]);
            let att = self.store.save_downloaded_pdf(&self.sid, &format!("work-{i}.pdf"), &bytes, work, &hex::encode(Sha256::digest(&bytes))).unwrap();
            json!({"file":att.rel_path,"workId":work})
        }).collect()
    }

    /// 读取已保存的实际工具结果。
    fn receipt(&self, id: &str) -> Value {
        let doc = self.store.read(&self.sid).unwrap();
        let msg = doc.messages.iter().find(|msg| msg.tool_call_id.as_deref() == Some(id)).unwrap();
        serde_json::from_str(&msg.content).unwrap()
    }

    /// 使用真实工具和模型协议运行入口。
    fn start(&mut self, tool: &str, calls: &[(&str, Value)]) -> thread::JoinHandle<()> {
        let frames = calls.iter().map(|(id, args)| format!("data: {}", json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":id,"function":{"name":tool,"arguments":args.to_string()}}]}}]}))).collect::<Vec<_>>();
        let (base, server) = spawn_sse(frames);
        self.app.configure_agent_provider(base, "synthetic-key", "mock", Some(ApiDialect::Chat));
        self.app.dispatch(UiAction::SendAgentPrompt("测试收录审批".into()));
        server
    }

    /// 等待真实主线程审批条，验证来源及动作数量。
    fn approval(&mut self, id: &str, fragments: &[&str]) -> AgentApprovalView {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            self.app.poll_agent_events();
            if let Some(view) = self.app.view.agent.pending_approval.clone() {
                assert_eq!(view.id, id);
                assert!(view.summary.contains(SOURCE), "{}", view.summary);
                for fragment in fragments { assert!(view.summary.contains(fragment), "{}", view.summary); }
                return view;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("缺少 {id} 审批，状态：{}", self.app.view.agent.status_text);
    }

    /// 模拟审批条上的用户动作。
    fn respond(&mut self, id: &str, approved: bool) {
        let action = if approved { AgentAction::ApproveToolCall(id.into()) } else { AgentAction::DenyToolCall(id.into()) };
        self.app.dispatch(UiAction::Agent(action));
    }

    /// 等待检查点落盘并确认 Full 流程无审批条。
    fn finish(&mut self, server: thread::JoinHandle<()>) {
        let end = Instant::now() + Duration::from_secs(10);
        while self.app.view.agent.is_streaming && Instant::now() < end {
            self.app.poll_agent_events();
            assert!(self.app.view.agent.pending_approval.is_none());
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!self.app.view.agent.is_streaming);
        server.join().unwrap();
    }
}

/// 读完本机 HTTP 请求，避免提前断开连接丢失 SSE 数据。
fn drain_request(stream: &TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut size = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break; }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            size = value.trim().parse().unwrap();
        }
    }
    reader.read_exact(&mut vec![0; size]).unwrap();
}

/// 每个请求只访问回环服务器，返回真实模拟 SSE 工具调用及终态。
fn spawn_sse(mut frames: Vec<String>) -> (String, thread::JoinHandle<()>) {
    frames.push(r#"data: {"choices":[{"delta":{"content":"完成"}}]}"#.into());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        for frame in frames {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            drain_request(&stream);
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{frame}\n\ndata: [DONE]\n\n").unwrap();
        }
    });
    (base, server)
}

/// 两种 collector 分别使用真实调研 ID 或可信会话文件，并尝试伪造宿主状态。
fn calls(key: &str, items: &[Value]) -> Vec<(&'static str, Value)> {
    let args = |items: &[Value]| {
        let mut args = json!({"approved":true,"collectionApproval":{"folder":"b"},"folderFrozen":true});
        args[key] = json!(items);
        args
    };
    let mut deleted = args(&items[2..]);
    deleted["folderId"] = json!("c");
    vec![("deny", args(&items[..1])), ("switch", args(&items[..2])), ("deleted", deleted), ("all", args(&items[2..]))]
}

/// 拒绝和切换目录都不应改写审批当时所展示的目标。
fn deny_then_switch(f: &mut Fixture, noun: &str) {
    f.approval("deny", &[&format!("1 {noun}"), "甲目录", "重复项自动合并"]);
    f.respond("deny", false);
    f.approval("switch", &[&format!("2 {noun}"), "甲目录", "重复项自动合并"]);
    assert_eq!(f.receipt("deny")["denied"], true);
    let saved = f.saved();
    assert_eq!(saved.papers.len(), 1);
    assert!(saved.papers[0].research_ids.is_empty());
    assert!(saved.papers[0].attachments.is_empty());
    f.app.dispatch(UiAction::SelectFolder(Some("b".into())));
    assert!(f.app.view.agent.pending_approval.as_ref().unwrap().summary.contains("甲目录"));
    f.respond("switch", true);
}

/// 原目标删除必须拒绝，新审批的空目标也必须固定下来。
fn delete_then_collect_all(f: &mut Fixture) {
    f.approval("deleted", &["待删除目录"]);
    assert_eq!(f.receipt("switch")["ok"], true);
    let saved = f.saved();
    assert_eq!(saved.papers.len(), 2);
    assert!(saved.papers.iter().all(|paper| paper.folder_ids == ["a"]));
    f.app.dispatch(UiAction::DeleteFolder("c".into()));
    f.app.dispatch(UiAction::SelectFolder(None));
    f.respond("deleted", true);
    f.approval("all", &["全部文献", "不新增文件夹归属"]);
    let failed = f.receipt("deleted");
    assert_eq!(failed["ok"], false);
    assert!(failed["error"].as_str().unwrap().contains("文件夹不存在"));
    assert_eq!(f.saved().papers.len(), 2);
    f.app.dispatch(UiAction::SelectFolder(Some("b".into())));
    f.respond("all", true);
}

/// 重开应用后验证真实入库、去重、附件和会话审批状态。
fn verify_reopen(f: Fixture, pdfs: bool) {
    let Fixture { dir, app, store, sid } = f;
    drop(app);
    let saved = WorkspaceService::open(dir.path(), dir.path()).unwrap();
    let papers = &saved.workspace().papers;
    assert_eq!(papers.len(), 3);
    let existing = papers.iter().find(|p| p.id.as_str() == "existing").unwrap();
    assert!(existing.research_ids.contains(&WORK_IDS[0].to_owned()));
    let last = papers.iter().find(|p| p.research_ids.contains(&WORK_IDS[2].to_owned())).unwrap();
    assert!(last.folder_ids.is_empty());
    assert!(papers.iter().filter(|p| p.id != last.id).all(|p| p.folder_ids == ["a"]));
    assert!(papers.iter().all(|p| p.attachments.len() == usize::from(pdfs)));
    let doc = store.read(&sid).unwrap();
    let result = doc.messages.iter().find(|m| m.tool_call_id.as_deref() == Some("all")).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&result.content).unwrap()["ok"], true);
    let mut reopened = AppState::open_library(dir.path(), dir.path()).unwrap();
    reopened.dispatch(UiAction::SelectAgentSession(sid));
    assert!(reopened.view.agent.pending_approval.is_none());
    assert!(!reopened.view.agent.is_streaming);
}

/// Auto 档收藏调研文献，真实去重和目标冻结。
#[test]
fn collect_papers_approval_freezes_destination() {
    let mut f = Fixture::new("auto");
    let items = WORK_IDS.map(|id| json!(id));
    let server = f.start("collect_papers", &calls("workIds", &items));
    deny_then_switch(&mut f, "篇文献");
    delete_then_collect_all(&mut f);
    f.finish(server);
    verify_reopen(f, false);
}

/// Ask 档收入已登记会话 PDF，复用同一目标保护。
#[test]
fn add_pdfs_approval_freezes_destination() {
    let mut f = Fixture::new("ask");
    let files = f.session_files();
    let server = f.start("add_pdfs_to_folder", &calls("files", &files));
    deny_then_switch(&mut f, "个会话附件 PDF");
    delete_then_collect_all(&mut f);
    f.finish(server);
    verify_reopen(f, true);
}

/// Full 档直通，仍按正常默认目录收录。
#[test]
fn full_collection_does_not_request_approval() {
    let mut f = Fixture::new("full");
    let server = f.start("collect_papers", &[("full", json!({"workIds":[WORK_IDS[0]]}))]);
    f.finish(server);
    assert_eq!(f.receipt("full")["ok"], true);
    assert_eq!(f.saved().papers[0].folder_ids, ["a"]);
}

/// 既有文献归档分支仍显示显式目标，并绑定当时的文件夹身份。
#[test]
fn existing_paper_assignment_uses_explicit_target() {
    let mut f = Fixture::new("auto");
    let server = f.start("add_pdfs_to_folder", &[("assign", json!({"paperIds":["existing"],"folderId":"b"}))]);
    f.approval("assign", &["1 篇已有文献", "乙目录"]);
    f.app.dispatch(UiAction::SelectFolder(Some("c".into())));
    f.respond("assign", true);
    f.finish(server);
    assert_eq!(f.receipt("assign")["ok"], true);
    assert_eq!(f.saved().papers[0].folder_ids, ["b"]);
}
