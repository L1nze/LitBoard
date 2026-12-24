//! Scopus 显式回环端点与真实 HTTP 安全单跳路径的隔离兼容。

use super::*;
use litboard_net::LiveHttpClient;
use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    thread,
    time::{Duration, Instant},
};

/// 在限定时间内接受回环连接。
fn accept(listener: &TcpListener) -> TcpStream {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok((stream, _)) = listener.accept() {
            return stream;
        }
        assert!(Instant::now() < deadline, "loopback request timed out");
        thread::sleep(Duration::from_millis(5));
    }
}

/// 核对回环请求的视图和密钥并发送模拟响应。
fn reply(listener: &TcpListener, view: &str, status: &str, payload: Value) {
    let mut stream = accept(listener);
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request = String::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
            break;
        }
        request.push_str(&line);
    }
    assert!(request.lines().next().unwrap().contains(view));
    assert!(
        request
            .to_ascii_lowercase()
            .contains(&format!("x-els-apikey: {}", KEY.to_ascii_lowercase()))
    );
    let body = payload.to_string();
    write!(stream,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
}

/// 验证真实回环HTTP下完整视图授权失败后降级。
#[test]
fn actual_loopback_scopus_complete_to_standard() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        reply(
            &listener,
            "view=COMPLETE",
            "403 Forbidden",
            json!({"error":"requires institutional entitlement"}),
        );
        reply(
            &listener,
            "view=STANDARD",
            "200 OK",
            json!({"search-results":{"entry":[row(1)]}}),
        );
    });
    let c =
        LiveDiscoveryClient::new(Arc::new(LiveHttpClient::for_llm())).with_scopus(base, KEY.into());
    let result = direct(&c, 1);
    server.join().unwrap();
    assert_eq!(result.unwrap().len(), 1);
}
