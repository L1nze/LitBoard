//! 便携配置版本与凭据归属的回归测试。
use litboard_sync::{merge_portable_configs, PortableConfigPayload};

/// 旧云端密钥不得覆盖本地轮换。
#[test]
fn recent_local_rotation_wins() {
    let local: PortableConfigPayload = serde_json::from_value(serde_json::json!({
        "version":2,"updatedAt":20,"rankProvider":"easyscholar","easyscholarApiKey":"new-test-key"
    })).unwrap();
    let remote: PortableConfigPayload = serde_json::from_value(serde_json::json!({
        "version":2,"updatedAt":10,"rankProvider":"scigreat","easyscholarApiKey":"old-test-key"
    })).unwrap();
    let merged = merge_portable_configs(&local, &remote);
    assert!(merged.merged.easyscholar_api_key == local.easyscholar_api_key, "旧密钥覆盖了新版本");
    assert_eq!(merged.merged.rank_provider, "easyscholar");
}

/// 构建特定地址的 AI 及翻译凭据。
fn provider(revision: i64, id: &str, address: &str, key: &str) -> PortableConfigPayload {
    serde_json::from_value(serde_json::json!({
        "version":2,"updatedAt":revision,"translatorProvider":"llm","translatorApiKey":key,
        "agentActiveProviderId":id,"agentProviders":[{"id":id,"baseUrl":address,"dialect":"chat","models":["sample"],"apiKey":key}]
    })).unwrap()
}

/// 新旧地址和服务商不能交换密钥。
#[test]
fn credential_fallback_requires_matching_provider_and_endpoint() {
    let older = provider(10, "sample", "https://first.example.invalid/", "old-test-key");
    let rotated = provider(20, "sample", "https://first.example.invalid/", "new-test-key");
    let same = merge_portable_configs(&rotated, &older).merged;
    assert!(same.agent_providers[0].api_key == rotated.agent_providers[0].api_key);
    assert!(same.translator_api_key == rotated.translator_api_key);
    let new_address = provider(20, "sample", "https://second.example.invalid/", "");
    let new_provider = provider(20, "other", "https://first.example.invalid/", "");
    for newer in [new_address, new_provider] {
        for merged in [merge_portable_configs(&newer, &older), merge_portable_configs(&older, &newer)] {
            assert!(merged.merged.agent_providers[0].api_key.is_empty());
            assert!(merged.merged.translator_api_key.is_empty());
        }
    }
    let unconfigured = provider(20, "sample", "https://first.example.invalid/", "");
    let merged = merge_portable_configs(&unconfigured, &older).merged;
    assert!(merged.agent_providers[0].api_key == older.agent_providers[0].api_key);
    assert!(merged.translator_api_key == older.translator_api_key);
}

/// 相同内容采用高版本，无需重复上传。
#[test]
fn same_body_adopts_remote_revision_without_upload() {
    let local = PortableConfigPayload { version: 2, updated_at: 5, ..Default::default() };
    let remote = PortableConfigPayload { updated_at: 9, ..local.clone() };
    let merged = merge_portable_configs(&local, &remote);
    assert!(merged.local_changed && !merged.should_upload_remote);
    assert_eq!(merged.merged.updated_at, 9);
}
