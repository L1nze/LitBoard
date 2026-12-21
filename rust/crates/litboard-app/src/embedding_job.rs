//! OpenAI 兼容向量探测和调研库索引。
#![forbid(unsafe_code)]
use crate::cred_vault::CRED_EMBED;
use crate::live_update::guarded_http;
use crate::settings_bg::BgJobResult;
use crate::state::{AppState, DispatchEffects};
use litboard_net::CancelToken;
use litboard_research::{EMBED_RECIPE, ResearchDb, VecEntry};
use serde::Deserialize;
use std::io::Read;
use std::path::Path;

struct EmbedClient {
    url: String,
    key: String,
    model: String,
    agent: ureq::Agent,
}

#[derive(Deserialize)]
struct Reply { data: Vec<Vector> }

#[derive(Deserialize)]
struct Vector { index: Option<usize>, embedding: Vec<f32> }

impl AppState {
    /// 校验配置后启动探测或增量构建。
    pub(super) fn start_embedding(&mut self, build: bool, fx: &mut DispatchEffects) {
        if self.settings_rt.bg.embedding_busy { fx.toast = Some("已有向量任务正在运行".into()); return; }
        if !self.save_settings_checked(fx) {
            self.view.settings.embed_status = self.view.settings.save_status.clone();
            return;
        }
        let client = match self.embedding_client() {
            Ok(c) => c,
            Err(e) => { self.view.settings.embed_status = e.clone(); fx.toast = Some(e); return; }
        };
        let dir = self.settings_rt.config_dir.join("research");
        let progress = self.settings_rt.bg.embedding_progress();
        self.settings_rt.bg.embedding_busy = true;
        self.view.settings.embed_status = if build { "正在构建向量索引…" } else { "正在测试向量嵌入…" }.into();
        self.settings_rt.bg.spawn(move |cancel| {
            let res = if build { client.build(&dir, &cancel, progress) } else {
                client.request(&["LitBoard"]).map(|v| format!("向量测试成功，维度 {}", v[0].len()))
            };
            BgJobResult::EmbeddingDone(res)
        });
    }

    /// 从凭据库加载专用密钥，限制本机服务地址。
    fn embedding_client(&self) -> Result<EmbedClient, String> {
        let cfg = &self.settings;
        if cfg.embed_model.is_empty() { return Err("未配置向量模型".into()); }
        let ollama = cfg.embed_provider == "ollama";
        let base = match cfg.embed_base_url.trim_end_matches('/') {
            "" if ollama => "http://127.0.0.1:11434/v1",
            "" => return Err("未配置向量服务地址".into()),
            value => value,
        };
        let url = format!("{}/embeddings", base.trim_end_matches("/embeddings"));
        let local = ollama && (url.starts_with("http://127.0.0.1:") || url.starts_with("http://127.0.0.1/"));
        if url.contains('?') { return Err("向量地址不能包含查询参数".into()); }
        guarded_http::target(&url, local)?;
        let key = self.credentials.get(CRED_EMBED).map_err(|_| "读取向量密钥失败")?.unwrap_or_default();
        if key.trim().is_empty() && !ollama { return Err("未配置向量密钥".into()); }
        Ok(EmbedClient { url, model: cfg.embed_model.clone(), key, agent: guarded_http::client(local, 60) })
    }
}

impl EmbedClient {
    /// 发送批量请求，限制响应大小且禁止跳转。
    fn request(&self, input: &[&str]) -> Result<Vec<Vec<f32>>, String> {
        let mut req = self.agent.post(&self.url);
        if !self.key.is_empty() { req = req.set("Authorization", &format!("Bearer {}", self.key)); }
        let resp = req.send_json(serde_json::json!({"input": input, "model": self.model})).map_err(|e| match e {
            ureq::Error::Status(status, _) => format!("向量服务 HTTP {status}"),
            ureq::Error::Transport(t) => format!("向量连接失败：{}", t.kind()),
        })?;
        if resp.status() != 200 { return Err(format!("向量服务 HTTP {}", resp.status())); }
        let mut bytes = Vec::new();
        resp.into_reader().take(8_388_609).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.len() > 8_388_608 { return Err("向量响应过大".into()); }
        let reply: Reply = serde_json::from_slice(&bytes).map_err(|_| "向量响应格式错误")?;
        ordered_vectors(reply, input.len())
    }

    /// 分批写入并通知主线程进度，失败时保留已提交批次。
    fn build(&self, dir: &Path, cancel: &CancelToken, progress: impl Fn(usize)) -> Result<String, String> {
        let mut db = ResearchDb::open(dir).map_err(|e| e.to_string())?;
        let mut count = 0;
        let mut dimension = None;
        loop {
            cancel.check().map_err(|e| e.to_string())?;
            let pending = db.pending_embeddings(&self.model, EMBED_RECIPE, 512).map_err(|e| e.to_string())?;
            if pending.is_empty() { return Ok(format!("向量索引构建完成，新增 {count} 篇")); }
            for batch in pending.chunks(16) {
                cancel.check().map_err(|e| e.to_string())?;
                let input: Vec<_> = batch.iter().map(|p| p.text.as_str()).collect();
                let vectors = self.request(&input).map_err(|e| format!("已写入 {count} 篇，{e}"))?;
                cancel.check().map_err(|e| e.to_string())?;
                if *dimension.get_or_insert(vectors[0].len()) != vectors[0].len() { return Err("向量维度变更".into()); }
                let rows: Vec<_> = batch.iter().zip(vectors).map(|(p, vector)| VecEntry {
                    work_id: p.work_id.clone(), model: self.model.clone(), recipe: EMBED_RECIPE,
                    content_hash: p.content_hash.clone(), vector,
                }).collect();
                count += db.vec_put(&rows).map_err(|e| e.to_string())?;
                progress(count);
            }
        }
    }
}

/// 按响应索引恢复顺序并校验维度、数量和数值。
fn ordered_vectors(reply: Reply, n: usize) -> Result<Vec<Vec<f32>>, String> {
    if reply.data.len() != n { return Err("向量数量不匹配".into()); }
    let dim = reply.data[0].embedding.len();
    let mut vectors = vec![Vec::new(); n];
    for item in reply.data {
        let i = item.index.or_else(|| (n == 1).then_some(0)).ok_or("向量缺少序号")?;
        if i >= n || !vectors[i].is_empty() || dim == 0 || item.embedding.len() != dim
            || item.embedding.iter().any(|v| !v.is_finite()) {
            return Err("向量索引或数值无效".into());
        }
        vectors[i] = item.embedding;
    }
    Ok(vectors)
}
