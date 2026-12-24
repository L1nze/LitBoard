//! 会话附件的登记归属、只读检索和授权视觉阅读。

#[path = "session_reference_text.rs"]
mod reference_text;
#[path = "session_reference_window.rs"]
mod window;
#[path = "session_reference_coverage.rs"]
mod coverage;

use crate::error::AgentError;
use crate::extra_tools::pdf_vision::{image_label, image_media, optional_id, read_bounded};
use crate::session_fs::{checked_session_dir, read_json_with_backup, resolve_safe_attachment_path};
use crate::session_store::{SessionStore, lock_session_store};
use crate::{SessionAttachment, SessionDocument};
use crate::tools::{ReadResult, ReadView, ToolExecutionContext, ToolRegistry, approve_image, fits_json};
pub use crate::research_tools_schema::session_tool_definitions;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// 注册当前会话已登记附件工具。
pub fn register_session_file_tools(reg: &mut ToolRegistry, store: SessionStore) {
    crate::extra_tools::pdf_vision::register_session(reg, store.clone());
    let listed = store.clone();
    let searched = store.clone();
    reg.register_paged_read("list_session_files", "列出会话附件与真实读取覆盖", false, move |args, ctx, view| {
        list_files(&listed, ctx.session_id, args, view).map(Into::into)
    });
    reg.register_paged_read("search_session_file", "按偏移检索会话附件关键词", false, move |args, ctx, view| {
        let (attachment, path) = reference_attachment(&searched, ctx.session_id, args)?;
        if image_mime(&path).is_some() {
            let mut out = reference_source(&attachment, ctx.session_id);
            out["status"] = json!("vision");
            out["note"] = json!("图片不能文本检索，支持视觉的模型可使用 read_session_file");
            return Ok(out.into());
        }
        let text = reference_text::read_reference_text(&path, ctx.cancel)?;
        window::search(&text, &attachment, ctx.session_id, args, view.text_cap, ctx.cancel).map(Into::into)
    });
    reg.register_paged_read("read_session_file", "分页续读会话正文或经授权查看图片", false, move |args, ctx, view| {
        let (attachment, path) = reference_attachment(&store, ctx.session_id, args)?;
        if let Some(mime) = image_mime(&path) { return read_image(&attachment, &path, mime, ctx, view); }
        let text = reference_text::read_reference_text(&path, ctx.cancel)?;
        Ok(window::read(&text, &attachment, ctx.session_id, args, view.text_cap).into())
    });
}

/// 分页返回附件登记信息和实际获取范围。
fn list_files(store: &SessionStore, sid: &str, args: &Value, view: &ReadView<'_>) -> Result<Value, AgentError> {
    let doc = store.read(sid)?;
    let total = doc.attachments.len();
    let offset = usize::try_from(args["fromIndex"].as_u64().unwrap_or(0)).unwrap_or(usize::MAX).min(total);
    let limit = args["limit"].as_u64().unwrap_or(20).clamp(1, 20) as usize;
    let mut files = Vec::new();
    for attachment in doc.attachments.iter().skip(offset).take(limit) {
        let mut coverage = coverage::Coverage::default();
        for msg in view.transcript { coverage.record(msg, sid, attachment); }
        files.push(json!({"id":attachment.id,"name":attachment.name,"relPath":attachment.rel_path,
            "file":attachment.rel_path,"label":attachment.label,"mime":attachment.mime,"size":attachment.size,
            "addedAt":attachment.added_at,"workId":attachment.research_work_id,"coverage":coverage.finish()}));
    }
    loop {
        let end = offset + files.len();
        let result = json!({"sessionId":sid,"total":total,"offset":offset,"count":files.len(),"files":files,
            "truncated":end<total,"nextFromIndex":(end<total).then_some(end)});
        if files.len() <= 1 || fits_json(&result, view.text_cap) { return Ok(result); }
        files.pop();
    }
}

/// 验证图像格式后按授权传输原始附件。
fn read_image(attachment: &SessionAttachment, path: &Path, mime: &str, ctx: &mut ToolExecutionContext<'_>, view: &ReadView<'_>)
    -> Result<ReadResult, AgentError> {
    view.require_vision()?;
    approve_image("read_session_file", ctx)?;
    let bytes = read_bounded(path, view.image_bytes as u64, ctx.cancel)?;
    if !valid_image(&bytes, mime) { return Err(AgentError::InvalidInput("附件图片格式与内容不匹配".into())); }
    let mut data = reference_source(attachment, ctx.session_id);
    data["status"] = json!("image_attached");
    data["mime"] = json!(mime);
    let media = vec![image_media(mime, &image_label(&data, None), &bytes)];
    Ok(ReadResult { data, media })
}

/// 取图片扩展名对应的模型媒体类型。
fn image_mime(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"), "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"), "gif" => Some("image/gif"),
        _ => None,
    }
}

/// 核对附件字节声明的图片格式。
fn valid_image(bytes: &[u8], mime: &str) -> bool {
    match mime {
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.get(12..16) == Some(b"IHDR"),
        "image/jpeg" => bytes.starts_with(b"\xff\xd8\xff"),
        "image/webp" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
        "image/gif" => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        _ => false,
    }
}

/// 生成不含宿主绝对路径的附件身份。
fn reference_source(attachment: &SessionAttachment, sid: &str) -> Value {
    json!({"sessionId":sid,"attachmentId":attachment.id,"file":attachment.rel_path,"source":attachment.rel_path})
}

/// 只解析当前会话登记的附件。
pub(crate) fn reference_attachment(store: &SessionStore, sid: &str, args: &Value) -> Result<(SessionAttachment, PathBuf), AgentError> {
    let name = ["file", "relPath", "name"].iter().find_map(|&key| args[key].as_str())
        .map(str::trim).filter(|s| !s.is_empty());
    if let Some(id) = optional_id(args)? {
        let (attachment, path) = store.registered_attachment(sid, id)?;
        if attachment.id != id || name.is_some_and(|value| !matches_attachment(&attachment, &value.replace('\\', "/"))) {
            return Err(AgentError::InvalidInput("指定的文件和附件 ID 不一致".into()));
        }
        return Ok((attachment, path));
    }
    let name = name.ok_or_else(|| AgentError::InvalidInput("缺少 file 或 attachmentId".into()))?;
    store.registered_attachment(sid, name)
}

impl SessionStore {
    /// 返回已登记附件和经过会话约束的文件。
    pub fn registered_attachment(&self, session_id: &str, file: &str) -> Result<(SessionAttachment, PathBuf), AgentError> {
        let _guard = lock_session_store();
        let entry = self.find_entry(session_id)?;
        let root = self.sessions_root().canonicalize()?;
        let session_dir = checked_session_dir(&root, &entry)?;
        let doc: SessionDocument = read_json_with_backup(&session_dir.join("session.json"))?;
        let file = file.replace('\\', "/");
        let att = doc.attachments.iter().find(|att| !att.id.is_empty() && att.id == file)
            .or_else(|| doc.attachments.iter().find(|att| matches_attachment(att, &file)))
            .ok_or_else(|| AgentError::NotFound("该文件未在当前会话登记".into()))?;
        let abs = resolve_safe_attachment_path(&session_dir, &att.rel_path)?;
        if !abs.is_file() { return Err(AgentError::NotFound(format!("会话附件不存在：{file}"))); }
        Ok((att.clone(), abs))
    }
}

/// 兼容旧附件名称与登记相对路径。
fn matches_attachment(att: &SessionAttachment, file: &str) -> bool {
    let rel_path = att.rel_path.replace('\\', "/");
    (!att.id.is_empty() && att.id == file) || att.name == file || rel_path == file
        || rel_path.strip_prefix("附件/") == Some(file)
}
