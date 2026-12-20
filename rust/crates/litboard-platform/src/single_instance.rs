//! 基于本机回环端口与原子锁文件的零 unsafe 单实例互斥与深链转交。

use crate::deep_link::{DeepLinkTarget, parse_litboard_url};
use crate::services::PlatformError;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const LOCK_FILE_NAME: &str = "litboard-instance.lock";
const MAX_PACKET_BYTES: u64 = 64 * 1024;
const IO_TIMEOUT: Duration = Duration::from_millis(500);

/// 次实例转交给主实例的参数与深链载荷。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecondInstanceMessage {
    /// 次实例启动参数列表。
    pub args: Vec<String>,
    /// 从启动参数解析出的有效深链。
    pub deep_links: Vec<DeepLinkTarget>,
}

/// 单实例获取结果。
pub enum AcquireOutcome {
    /// 成功成为主实例，持有锁与监听守卫。
    Primary(SingleInstanceGuard),
    /// 已有主实例运行，本次参数已转交完毕。
    ForwardedToPrimary,
}

#[derive(Serialize, Deserialize)]
struct LockRecord {
    port: u16,
    token: String,
    pid: u32,
}

#[derive(Serialize, Deserialize)]
struct ForwardPacket {
    token: String,
    args: Vec<String>,
}

/// 主实例生命周期守卫，Drop 时停止监听并清理锁文件。
pub struct SingleInstanceGuard {
    lock_path: PathBuf,
    port: u16,
    stopped: Arc<AtomicBool>,
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(100));
        let _ = fs::remove_file(&self.lock_path);
    }
}

/// 生成每次启动唯一的鉴权口令。
fn make_token() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{}-{nanos}", std::process::id())
}

/// 尝试将启动参数转交给已存在的本机主实例。
fn try_forward(lock_path: &Path, args: &[String]) -> bool {
    let Ok(text) = fs::read_to_string(lock_path) else { return false };
    let Ok(record) = serde_json::from_str::<LockRecord>(&text) else { return false };
    let addr = SocketAddr::from(([127, 0, 0, 1], record.port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, IO_TIMEOUT) else { return false };
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let packet = ForwardPacket { token: record.token, args: args.to_vec() };
    let Ok(bytes) = serde_json::to_vec(&packet) else { return false };
    stream.write_all(&bytes).is_ok()
}

/// 处理单条次实例连接（带超时、64 KiB 读取上限与口令鉴权）。
fn handle_connection(
    stream: TcpStream,
    token: &str,
    on_message: &Arc<dyn Fn(SecondInstanceMessage) + Send + Sync>,
) {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let mut buf = Vec::new();
    if stream.take(MAX_PACKET_BYTES).read_to_end(&mut buf).is_err() {
        return;
    }
    let Ok(packet) = serde_json::from_slice::<ForwardPacket>(&buf) else { return };
    if packet.token != token {
        return;
    }
    let deep_links = packet.args.iter().filter_map(|a| parse_litboard_url(a)).collect();
    on_message(SecondInstanceMessage { args: packet.args, deep_links });
}

/// 启动后台监听线程接收次实例发来的深链参数。
fn spawn_listener(
    listener: TcpListener,
    token: String,
    stopped: Arc<AtomicBool>,
    on_message: Arc<dyn Fn(SecondInstanceMessage) + Send + Sync>,
) {
    thread::spawn(move || {
        for incoming in listener.incoming() {
            if stopped.load(Ordering::SeqCst) {
                break;
            }
            if let Ok(stream) = incoming {
                handle_connection(stream, &token, &on_message);
            }
        }
    });
}

/// 原子写入本机锁文件；并发竞争时返回 `AlreadyExists`。
fn write_lock_file(lock_path: &Path, port: u16, token: &str) -> Result<(), std::io::Error> {
    let record = LockRecord { port, token: token.to_owned(), pid: std::process::id() };
    let bytes = serde_json::to_vec(&record).map_err(|e| std::io::Error::other(e.to_string()))?;
    let mut file = OpenOptions::new().write(true).create_new(true).open(lock_path)?;
    file.write_all(&bytes)
}

/// 获取单实例锁；若已有活跃主实例则转发参数并返回 `ForwardedToPrimary`。
pub fn acquire_or_forward(
    runtime_dir: &Path,
    args: &[String],
    on_message: impl Fn(SecondInstanceMessage) + Send + Sync + 'static,
) -> Result<AcquireOutcome, PlatformError> {
    fs::create_dir_all(runtime_dir).map_err(|e| PlatformError::Io(e.to_string()))?;
    let lock_path = runtime_dir.join(LOCK_FILE_NAME);
    if lock_path.exists() {
        if try_forward(&lock_path, args) {
            return Ok(AcquireOutcome::ForwardedToPrimary);
        }
        let _ = fs::remove_file(&lock_path);
    }
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| PlatformError::Io(e.to_string()))?;
    let port = listener.local_addr().map_err(|e| PlatformError::Io(e.to_string()))?.port();
    let token = make_token();
    if let Err(err) = write_lock_file(&lock_path, port, &token) {
        if err.kind() == ErrorKind::AlreadyExists && try_forward(&lock_path, args) {
            return Ok(AcquireOutcome::ForwardedToPrimary);
        }
        return Err(PlatformError::Io(err.to_string()));
    }
    let stopped = Arc::new(AtomicBool::new(false));
    spawn_listener(listener, token, Arc::clone(&stopped), Arc::new(on_message));
    Ok(AcquireOutcome::Primary(SingleInstanceGuard { lock_path, port, stopped }))
}
