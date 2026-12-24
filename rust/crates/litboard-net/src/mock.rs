//! 可测内存桩：MockDnsResolver 与 MockHttpClient，无需任何真实外网请求。

use crate::cancel::CancelToken;
use crate::client::{DnsResolver, HttpClient, HttpRequest, HttpResponse, SseStream};
use crate::error::NetError;
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

/// 内存可测 DNS 解析桩。
#[derive(Debug, Default, Clone)]
pub struct MockDnsResolver {
    records: Arc<Mutex<HashMap<String, Vec<IpAddr>>>>,
}

impl MockDnsResolver {
    /// 绑定主机到指定 IP 列表。
    pub fn bind(&self, host: &str, ips: Vec<IpAddr>) {
        let mut map = self.records.lock().unwrap_or_else(|e| e.into_inner());
        map.insert(host.to_ascii_lowercase(), ips);
    }
}

impl DnsResolver for MockDnsResolver {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, NetError> {
        let map = self.records.lock().unwrap_or_else(|e| e.into_inner());
        map.get(&host.to_ascii_lowercase())
            .cloned()
            .ok_or_else(|| NetError::Transport(format!("mock DNS 未配置：{host}")))
    }
}

/// 内存可测 HTTP/SSE 桩，按队列回放响应并记录发出的请求。
#[derive(Debug, Default, Clone)]
pub struct MockHttpClient {
    responses: Arc<Mutex<VecDeque<Result<HttpResponse, NetError>>>>,
    streams: Arc<Mutex<VecDeque<Result<SseStream, NetError>>>>,
    recorded: Arc<Mutex<Vec<HttpRequest>>>,
}

impl MockHttpClient {
    /// 预置一条非流式响应或错误。
    pub fn push_response(&self, item: Result<HttpResponse, NetError>) {
        self.responses.lock().unwrap_or_else(|e| e.into_inner()).push_back(item);
    }

    /// 预置一条 SSE 流响应或错误。
    pub fn push_stream(&self, item: Result<SseStream, NetError>) {
        self.streams.lock().unwrap_or_else(|e| e.into_inner()).push_back(item);
    }

    /// 读取已记录的全部发出请求。
    pub fn recorded_requests(&self) -> Vec<HttpRequest> {
        self.recorded.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl HttpClient for MockHttpClient {
    /// 记录模拟单次请求并回放队列中的预设响应。
    fn send_once(&self, req: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError> {
        self.send(req, cancel)
    }

    fn send(&self, req: &HttpRequest, cancel: &CancelToken) -> Result<HttpResponse, NetError> {
        cancel.check()?;
        self.recorded.lock().unwrap_or_else(|e| e.into_inner()).push(req.clone());
        self.responses
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front()
            .unwrap_or_else(|| Err(NetError::Transport("mock HTTP 队列已空".to_string())))
    }

    fn send_stream(&self, req: &HttpRequest, cancel: &CancelToken) -> Result<SseStream, NetError> {
        cancel.check()?;
        self.recorded.lock().unwrap_or_else(|e| e.into_inner()).push(req.clone());
        self.streams
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front()
            .unwrap_or_else(|| Err(NetError::Transport("mock SSE 队列已空".to_string())))
    }
}
