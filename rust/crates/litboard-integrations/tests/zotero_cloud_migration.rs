//! Zotero 云附件独立键、限流与进度的离线回归。
use litboard_integrations::{HttpRequest, HttpResponse, HttpTransport, IntegrationError};
use litboard_integrations::zotero_cloud::migrate_with_progress;
use litboard_protocol::WorkspaceSnapshot;
use std::collections::BTreeMap;

struct Transport { calls: Vec<String>, limited: u16 }

impl HttpTransport for Transport {
    /// 第一份成功，第二份限流，后续请求不应发生。
    fn send(&mut self, request: HttpRequest) -> Result<HttpResponse, IntegrationError> {
        self.calls.push(request.url);
        let (status, body) = if self.calls.len() == 1 { (200, zip_pdf()) } else { (self.limited, Vec::new()) };
        Ok(HttpResponse { status, headers: BTreeMap::from([("Retry-After".into(), "60".into())]), body })
    }
}

/// 构造最小 STORE ZIP PDF 条目。
fn zip_pdf() -> Vec<u8> {
    let name = b"two.pdf";
    let pdf = b"%PDF-1.7 synthetic";
    let mut bytes = vec![0; 30];
    bytes[..4].copy_from_slice(b"PK\x03\x04");
    bytes[18..22].copy_from_slice(&(pdf.len() as u32).to_le_bytes());
    bytes[22..26].copy_from_slice(&(pdf.len() as u32).to_le_bytes());
    bytes[26..28].copy_from_slice(&(name.len() as u16).to_le_bytes());
    bytes.extend_from_slice(name);
    bytes.extend_from_slice(pdf);
    bytes
}

/// 多附件中主PDF已存在时仍需恢复其他PDF。
#[test]
fn multi_attachment_progress_stops_on_429_and_503() {
    for status in [429,503] {
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("primary.pdf");
        std::fs::write(&primary, b"primary").unwrap();
        let mut ws: WorkspaceSnapshot = serde_json::from_value(serde_json::json!({"papers":[{"id":"paper1", "zoteroKey":"PAPER001",
            "zoteroAttachmentKey":"FIRST001", "attachments":[
                {"id":"att1", "kind":"pdf", "path":primary, "zoteroKey":"FIRST001"},
                {"id":"att2", "kind":"pdf", "zoteroKey":"SECOND01"},
                {"id":"att3", "kind":"pdf", "zoteroKey":"THIRD001"},
                {"id":"att4", "kind":"pdf", "zoteroKey":"FOURTH01"}
            ]}]})).unwrap();
        let mut transport = Transport { calls: Vec::new(), limited: status };
        let mut progress = Vec::new();
        let result = migrate_with_progress(&mut transport, "http://offline.invalid/zotero", &BTreeMap::new(), &mut ws, dir.path(), |d,t| progress.push((d,t))).unwrap();
        assert_eq!((result.downloaded, result.existing, result.failed), (1,1,0));
        assert!(result.rate_limited);
        assert_eq!(transport.calls.len(), 2);
        assert!(transport.calls[0].ends_with("SECOND01.zip"));
        assert!(transport.calls[1].ends_with("THIRD001.zip"));
        assert_eq!(progress, vec![(0,4),(1,4),(2,4),(3,4),(4,4)]);
        assert!(result.issues.iter().any(|r| r.key == "FOURTH01" && r.category == "not_migrated"));
        assert_eq!(std::fs::read(&ws.papers[0].attachments[0].path).unwrap(), b"primary");
        assert_eq!(std::fs::read(&ws.papers[0].attachments[1].path).unwrap(), b"%PDF-1.7 synthetic");
        assert!(ws.papers[0].attachments[2].path.is_empty());
    }
}
