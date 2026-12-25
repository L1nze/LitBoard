//! 用仿真 Word 对象验证实际桥接脚本。

use super::{BOOTSTRAP, bridge_script};
use std::fs;
use std::process::Command;

/// 离线验证域、格式、冲突及副本保护。
#[test]
fn word_bridge_offline_contract() {
    let builder = tempfile::Builder::new();
    let dir = match std::env::var_os("LITBOARD_WORD_TEST_DIR") {
        Some(path) => builder.tempdir_in(path),
        None => builder.tempdir(),
    }.unwrap();
    let bridge = dir.path().join("bridge.ps1");
    let mock = dir.path().join("contract.ps1");
    fs::write(&bridge, bridge_script()).unwrap();
    let mock_script = [
        include_str!("word_bridge_bibliography_mock.ps1"),
        include_str!("../tests/word_flat_opc_fixture.ps1"),
        include_str!("word_bridge_mock.ps1"),
    ]
    .join("\n");
    fs::write(&mock, mock_script).unwrap();
    let out = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", "& ([scriptblock]::Create([IO.File]::ReadAllText($env:LB_WORD_CONTRACT)))"])
        .env_remove("PSModulePath")
        .env("LB_WORD_CONTRACT", mock)
        .env("LB_WORD_SCRIPT", bridge)
        .env("LB_WORD_MOCK", dir.path())
        .env("LB_WORD_BOOTSTRAP", BOOTSTRAP)
        .output().unwrap();
    assert!(out.status.success(), "{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains("Word bridge offline contract passed"));
}
