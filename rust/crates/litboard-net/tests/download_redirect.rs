//! 只使用回环服务验证单跳传输，正式策略禁止访问回环地址。
use litboard_net::{CancelToken, HttpClient, HttpRequest, LiveHttpClient, SafeHttpConfig, UrlPolicy};
use std::io::{Read, Write};

/// 下载器需要拿到原始跳转，避免未审核的重定向。
#[test]
fn receives_location_without_automatic_redirect_or_error_body() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/landing",listener.local_addr().unwrap());
    assert!(LiveHttpClient::for_downloads().verify_target(&url).is_err());
    let server = std::thread::spawn(move || {
        let (mut stream,_) = listener.accept().unwrap();
        let mut bytes = [0u8;1024];
        let n = stream.read(&mut bytes).unwrap();
        assert!(bytes[..n].starts_with(b"GET /landing "));
        stream.write_all(b"HTTP/1.1 302 Found\r\nLocation: /paper.pdf\r\nContent-Length: 5\r\nConnection: close\r\n\r\nmoved").unwrap();
    });
    let config = SafeHttpConfig { url_policy: UrlPolicy::HttpsOrLocalhost, ..Default::default() };
    let client = LiveHttpClient::new(config).with_manual_redirects();
    let response = client.send(&HttpRequest::get(&url), &CancelToken::new()).unwrap();
    assert_eq!(response.status, 302);
    assert_eq!(response.header("location"), Some("/paper.pdf"));
    assert!(response.body.is_empty());
    server.join().unwrap();
}
