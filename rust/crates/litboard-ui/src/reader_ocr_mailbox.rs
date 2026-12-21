//! 阅读标签页的后台识别消息。

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, mpsc};

/// 单个任务的识别进度或最终结果。
#[derive(Debug)]
pub enum ReaderOcrUpdate {
    /// 已完成百分比。
    Progress(u8),
    /// 已回写的逐页正文。
    Finished(BTreeMap<usize, String>),
    /// 中止或失败原因。
    Failed(String),
}

/// 同一标签视图副本共享接收端。
#[derive(Debug, Clone)]
pub struct ReaderOcrMailbox(Arc<Mutex<mpsc::Receiver<ReaderOcrUpdate>>>);

impl PartialEq for ReaderOcrMailbox {
    /// 用任务身份比较接收端。
    fn eq(&self, other: &Self) -> bool { Arc::ptr_eq(&self.0, &other.0) }
}

impl ReaderOcrMailbox {
    /// 为新任务建立独立消息通道。
    pub fn channel() -> (mpsc::Sender<ReaderOcrUpdate>, Self) {
        let (tx, rx) = mpsc::channel();
        (tx, Self(Arc::new(Mutex::new(rx))))
    }

    /// 非阻塞读取最新进度或结果。
    pub fn poll(&self) -> Option<ReaderOcrUpdate> {
        let rx = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut last = None;
        loop {
            match rx.try_recv() {
                Ok(ReaderOcrUpdate::Progress(pct)) => last = Some(ReaderOcrUpdate::Progress(pct)),
                Ok(update) => return Some(update),
                Err(mpsc::TryRecvError::Empty) => return last,
                Err(mpsc::TryRecvError::Disconnected) => return Some(ReaderOcrUpdate::Failed("识别线程异常退出".into())),
            }
        }
    }
}
