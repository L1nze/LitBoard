//! 真实 `LiveHttpClient` 端到端测试（基于本机 `127.0.0.1` `TcpListener`，覆盖 SSE、重定向、SSRF、429 与取消）。

use litboard_net::{
    CancelToken, HostThrottle, HostThrottlePolicy, HttpClient, HttpRequest, LiveHttpClient,
    MockDnsResolver, NetError, SafeHttpConfig, SystemClock, UrlPolicy,
};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// 读完请求体再关闭连接，避免 Windows 重置连接。
fn read_http_head(stream: &mut TcpStream) -> String {
    let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
    let mut head = String::new();
    let mut line = String::new();
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        if line == "\r\n" || line == "\n" {
            break;
        }
        head.push_str(&line);
        line.clear();
    }
    let length = head.lines().filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .map_or(0, |(_, value)| value.trim().parse::<u64>().expect("content length"));
    std::io::copy(&mut reader.take(length), &mut std::io::sink()).expect("read request body");
    head
}

/// 启动单次响应的本机测试 HTTP 服务，返回监听地址与后台线程句柄。
fn spawn_one_shot<F>(handler: F) -> (String, thread::JoinHandle<()>)
where
    F: FnOnce(TcpStream) + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = format!("http://{}", listener.local_addr().expect("local addr"));
    let handle = thread::spawn(move || {
        if let Ok((stream, _)) = listener.accept() {
            handler(stream);
        }
    });
    (addr, handle)
}

#[test]
fn live_client_streams_sse_lines_and_normal_json_over_loopback() {
    let (sse_base, h1) = spawn_one_shot(|mut stream| {
        let _head = read_http_head(&mut stream);
        let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(b"data: {\"delta\":\"hello\"}\n\n");
        let _ = stream.flush();
        thread::sleep(Duration::from_millis(30));
        let _ = stream.write_all(b"data: [DONE]\n\n");
        let _ = stream.flush();
    });
    let client = LiveHttpClient::for_llm();
    let cancel = CancelToken::new();
    let req = HttpRequest::post_json(format!("{sse_base}/v1/chat/completions"), r#"{"stream":true}"#);
    let mut seen = Vec::new();
    let meta = client
        .send_stream_lines(&req, &cancel, &mut |line| {
            if !line.is_empty() {
                seen.push(line.to_string());
            }
            Ok(())
        })
        .expect("live SSE should succeed");
    assert_eq!(meta.status, 200);
    assert_eq!(seen, vec![r#"data: {"delta":"hello"}"#, "data: [DONE]"]);
    let _ = h1.join();

    let (json_base, h2) = spawn_one_shot(|mut stream| {
        let _head = read_http_head(&mut stream);
        let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\n\r\n{\"ok\":true}";
        let _ = stream.write_all(resp.as_bytes());
    });
    let resp = client.send(&HttpRequest::get(format!("{json_base}/models")), &cancel).expect("GET ok");
    assert_eq!(resp.status, 200);
    assert_eq!(resp.text(), r#"{"ok":true}"#);
    let _ = h2.join();
}

/// 验证跨源跳转时敏感头被剥离，普通头继续传递。
#[test]
fn live_client_strips_sensitive_headers_on_cross_origin_redirect() {
    let captured = Arc::new(Mutex::new(String::new()));
    let cap_clone = Arc::clone(&captured);
    let (target_base, h_target) = spawn_one_shot(move |mut stream| {
        let head = read_http_head(&mut stream);
        *cap_clone.lock().unwrap() = head;
        let resp = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
        let _ = stream.write_all(resp.as_bytes());
    });
    let loc = format!("{target_base}/final");
    let (redir_base, h_redir) = spawn_one_shot(move |mut stream| {
        let _head = read_http_head(&mut stream);
        let resp = format!("HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\n\r\n");
        let _ = stream.write_all(resp.as_bytes());
    });

    let client = LiveHttpClient::for_llm();
    let req = cross_origin_redirect_request(&redir_base);
    let resp = client.send(&req, &CancelToken::new()).expect("redirect ok");
    assert_eq!(resp.text(), "ok");
    let _ = h_redir.join();
    let _ = h_target.join();

    let forwarded = captured.lock().unwrap().to_ascii_lowercase();
    assert!(!forwarded.contains("authorization:"), "Authorization must be stripped: {forwarded}");
    assert!(!forwarded.contains("cookie:"), "Cookie must be stripped: {forwarded}");
    assert!(!forwarded.contains("x-api-key:"), "x-api-key must be stripped: {forwarded}");
    assert!(!forwarded.contains("x-els-apikey:"), "Elsevier key must be stripped");
    assert!(forwarded.contains("x-trace: keep-me"), "non-sensitive header should remain");
}

/// 构造携带合成认证头与普通跟踪头的请求。
fn cross_origin_redirect_request(redir_base: &str) -> HttpRequest {
    let mut req = HttpRequest::get(format!("{redir_base}/start"));
    req.headers.insert("Authorization".into(), "Bearer super-secret".into());
    req.headers.insert("Cookie".into(), "sid=abc".into());
    req.headers.insert("x-api-key".into(), "ant-secret".into());
    req.headers.insert("X-ELS-APIKey".into(), "simulated-elsevier".into());
    req.headers.insert("X-Trace".into(), "keep-me".into());
    req
}

/// 验证授权头不会随重定向到达第二站。
#[test]
fn live_client_app_key_redirect_never_reaches_second_origin() {
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    target.set_nonblocking(true).unwrap();
    let loc = format!("http://{}/final", target.local_addr().unwrap());
    let (base, handle) = spawn_one_shot(move |mut stream| {
        let head = read_http_head(&mut stream).to_ascii_lowercase();
        assert!(head.contains("x-app-key: simulated"));
        stream.write_all(format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
    });
    let mut req = HttpRequest::post_json(format!("{base}/start"), "{}");
    req.timeout_ms = 1000;
    req.headers.insert("X-App-Key".into(), "simulated".into());
    let result = LiveHttpClient::for_llm().send(&req, &CancelToken::new());
    handle.join().unwrap();
    assert!(matches!(result, Err(NetError::HttpStatus { status: 307, .. })));
    assert!(matches!(target.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
}

#[test]
fn live_client_enforces_ssrf_blocking_and_429_quota_gate() {
    let dns = Arc::new(MockDnsResolver::default());
    dns.bind("rebind.example.com", vec!["10.0.0.8".parse::<IpAddr>().unwrap()]);
    let client = LiveHttpClient::with_components(
        SafeHttpConfig { url_policy: UrlPolicy::HttpsOrLocalhost, ..SafeHttpConfig::default() },
        dns,
        HostThrottle::new(HostThrottlePolicy { concurrency: 4, min_interval_ms: 0 }),
        Arc::new(SystemClock),
    );
    let cancel = CancelToken::new();
    assert!(matches!(client.send(&HttpRequest::get("file:///etc/passwd"), &cancel), Err(NetError::BlockedScheme(_))));
    assert!(matches!(client.send(&HttpRequest::get("https://169.254.169.254/latest"), &cancel), Err(NetError::BlockedIp(_))));
    assert!(matches!(client.send(&HttpRequest::get("https://rebind.example.com/v1"), &cancel), Err(NetError::BlockedIp(_))));

    let (base, handle) = spawn_one_shot(|mut stream| {
        let _head = read_http_head(&mut stream);
        let resp = "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 3600\r\nContent-Length: 4\r\n\r\nslow";
        let _ = stream.write_all(resp.as_bytes());
    });
    let req = HttpRequest::get(format!("{base}/v1/chat"));
    let err1 = client.send(&req, &cancel).expect_err("429 triggers quota block");
    assert!(matches!(err1, NetError::QuotaBlocked { retry_after_secs: 3600, .. }));
    let err2 = client.send(&req, &cancel).expect_err("second call blocked locally without network");
    assert!(matches!(err2, NetError::QuotaBlocked { .. }));
    let _ = handle.join();
}

#[test]
fn live_client_interrupts_stalled_sse_stream_on_cancel() {
    let (base, handle) = spawn_one_shot(|mut stream| {
        let _head = read_http_head(&mut stream);
        let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(b"data: {\"part\":1}\n\n");
        let _ = stream.flush();
        thread::sleep(Duration::from_secs(5));
    });
    let client = LiveHttpClient::for_llm();
    let cancel = CancelToken::new();
    let cancel_bg = cancel.clone();
    let started = Instant::now();
    let req = HttpRequest::post_json(format!("{base}/stream"), "{}");
    let err = client
        .send_stream_lines(&req, &cancel, &mut |line| {
            if line.contains("part") {
                cancel_bg.cancel();
            }
            Ok(())
        })
        .expect_err("cancelled stream must stop promptly");
    assert!(matches!(err, NetError::Cancelled));
    assert!(started.elapsed() < Duration::from_secs(2), "cancel took too long: {:?}", started.elapsed());
    drop(handle);
}

#[test]
fn live_client_waits_for_slow_status_line_beyond_poll_slice() {
    let (base, handle) = spawn_one_shot(|mut stream| {
        let _head = read_http_head(&mut stream);
        thread::sleep(Duration::from_millis(700));
        let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(b"data: {\"delta\":\"slow-ttfb-ok\"}\n\n");
        let _ = stream.write_all(b"data: [DONE]\n\n");
        let _ = stream.flush();
    });
    let client = LiveHttpClient::for_llm();
    let req = HttpRequest::post_json(format!("{base}/v1/chat/completions"), r#"{"stream":true}"#);
    let mut seen = Vec::new();
    let meta = client
        .send_stream_lines(&req, &CancelToken::new(), &mut |line| {
            if !line.is_empty() {
                seen.push(line.to_string());
            }
            Ok(())
        })
        .expect("slow TTFB status line must not time out at 350ms");
    assert_eq!(meta.status, 200);
    assert_eq!(seen, vec![r#"data: {"delta":"slow-ttfb-ok"}"#, "data: [DONE]"]);
    let _ = handle.join();
}

#[test]
fn live_client_cancels_slow_status_line_from_other_thread() {
    let (base, handle) = spawn_one_shot(|mut stream| {
        let _head = read_http_head(&mut stream);
        thread::sleep(Duration::from_secs(5));
    });
    let client = LiveHttpClient::for_llm();
    let cancel = CancelToken::new();
    let cancel_bg = cancel.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(120));
        cancel_bg.cancel();
    });
    let started = Instant::now();
    let req = HttpRequest::post_json(format!("{base}/v1/responses"), r#"{"stream":true}"#);
    let err = client
        .send_stream_lines(&req, &cancel, &mut |_| Ok(()))
        .expect_err("cancelled slow TTFB must return Cancelled");
    assert!(matches!(err, NetError::Cancelled));
    assert!(started.elapsed() < Duration::from_secs(2), "cancel took too long: {:?}", started.elapsed());
    drop(handle);
}
