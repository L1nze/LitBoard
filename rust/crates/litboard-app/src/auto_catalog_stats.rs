//! 在专用只读连接统计两库，避免设置页渲染时等待写锁或重复扫描文献。
use rusqlite::{Connection,OpenFlags};
use std::{path::PathBuf, sync::mpsc::{self,Receiver,TryRecvError}, time::{Duration,Instant}};

#[derive(Default)]
pub(super) struct Stats {
    pending:Option<Receiver<(String,String)>>,
    next:Option<Instant>,
    visible:bool,
    dirty:bool,
}

impl Stats {
    /// 批量写入完成后只请求一次统计。
    pub(super) fn invalidate(&mut self) {self.dirty=true;}

    /// 仅在数据管理页可见时启动后台统计。
    pub(super) fn poll(&mut self, visible:bool, dir:&std::path::Path, available:bool) -> Option<(String,String)> {
        if !visible {
            *self=Self::default();
            return None;
        }
        if !self.visible {
            self.visible=true;
            self.dirty=true;
        }
        if let Some(rx)=&self.pending {
            match rx.try_recv() {
                Ok(stats)=>{self.pending=None; return Some(stats);}
                Err(TryRecvError::Empty)=>return None,
                Err(TryRecvError::Disconnected)=>self.pending=None,
            }
        }
        if self.dirty && self.next.is_none_or(|t|Instant::now()>=t) {
            self.request(dir.to_owned(),available);
        }
        None
    }

    /// 忙时合并请求，退出或换库后丢弃旧回执。
    fn request(&mut self, dir:PathBuf, available:bool) {
        let (tx,rx)=mpsc::channel();
        self.pending=Some(rx);
        self.dirty=false;
        self.next=Some(Instant::now()+Duration::from_secs(2));
        let _=std::thread::Builder::new().name("index-stats".into()).spawn(move || {
            let catalog=if available {
                match litboard_research::ResearchDb::stats_at(&dir) {
                    Ok(s)=>format!("调研库共 {} 篇文献（含摘要 {} 篇 · 来源 {} 个）",s.total,s.with_abstract,s.sources),
                    Err(e)=>format!("调研库统计失败：{e}"),
                }
            } else {"调研库不可用".into()};
            let fulltext=count(&dir).unwrap_or_else(|_|"全文索引统计暂不可用".into());
            let _=tx.send((catalog,fulltext));
        });
    }

    /// 等待回执或延迟刷新。
    pub(super) fn waiting(&self)->bool { self.pending.is_some() || (self.visible && self.dirty) }
}

/// 仅读取主库索引计数，不载入压缩正文。
fn count(dir:&std::path::Path)->rusqlite::Result<String> {
    let conn=Connection::open_with_flags(dir.join("litboard.sqlite"),OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let (indexed,total):(i64,i64)=conn.query_row(
        "SELECT (SELECT count(*) FROM pdf_text), (SELECT count(*) FROM papers WHERE deleted_at IS NULL)",
        [],|r|Ok((r.get(0)?,r.get(1)?))
    )?;
    Ok(format!("已索引 {indexed} 份附件（库内活跃文献 {total} 篇）"))
}
