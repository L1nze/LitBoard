//! 模拟期刊查询阻塞并验证锁的释放时机。
use super::*;

struct LockProbe(Arc<SharedResearchDb>);
impl HttpClient for LockProbe {
    /// 探测网络请求期间数据库锁并返回等级响应。
    fn send(&self, _: &HttpRequest, _: &CancelToken) -> Result<HttpResponse, NetError> {
        let db = Arc::clone(&self.0);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || db.with_db(|_| tx.send(()).unwrap()));
        assert!(
            rx.recv_timeout(std::time::Duration::from_secs(2)).is_ok(),
            "network callback must not hold research database mutex"
        );
        Ok(response(
            200,
            json!({"code":200,"results":[{"data":{"jcr":"Q1"}}]}),
        ))
    }
    /// 禁止期刊筛查锁探测发起流式请求。
    fn send_stream(&self, _: &HttpRequest, _: &CancelToken) -> Result<SseStream, NetError> {
        unreachable!()
    }
}

/// 验证期刊等级查询期间其他线程可访问调研库。
#[test]
fn shared_database_is_unlocked_while_request_runs() {
    let db = Arc::new(SharedResearchDb::open_in_memory().unwrap());
    let client = LockProbe(Arc::clone(&db));
    let mut works = vec![work(1, "Lock probe", &["0028-0836"])];
    assert_eq!(
        screen(
            &mut works,
            "Q1",
            &db,
            &client,
            &config("scigreat"),
            &CancelToken::new()
        )
        .unwrap()
        .kept,
        1
    );
}
