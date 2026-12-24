//! 运行形态识别及正式版本附件约束。
use std::path::Path;

/// 从发布文件名识别便携版，兼容旧版启动环境。
pub(crate) fn is_portable() -> bool {
    std::env::var_os("PORTABLE_EXECUTABLE_FILE").is_some_and(|s| !s.is_empty())
        || std::env::current_exe().is_ok_and(|path| portable_name(&path))
}

/// 识别便携发布文件及同名简写。
fn portable_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else { return false };
    let name = name.to_ascii_lowercase();
    name == "litboard-portable.exe" || name.strip_prefix("litboard-portable-")
        .and_then(|s| s.strip_suffix("-x64.exe")).is_some_and(|v| stable_version(v) == Some(v))
}

/// 限定稳定版标签并拒绝前导零与溢出。
pub(super) fn stable_version(tag: &str) -> Option<&str> {
    let version = tag.strip_prefix('v').unwrap_or(tag);
    let valid = version.split('.').all(|part| {
        (part == "0" || !part.starts_with('0')) && part.bytes().all(|b| b.is_ascii_digit())
            && part.parse::<u64>().is_ok()
    });
    (valid && version.split('.').count() == 3).then_some(version)
}

/// 保留通用选择入口的旧附件优先级。
pub(super) fn packages(version: &str) -> [String; 3] {
    [
        format!("LitBoard-Setup-{version}-x64.exe"),
        "LitBoard-Rust-Setup.exe".to_owned(),
        format!("LitBoard-Portable-{version}-x64.exe"),
    ]
}

/// 正式更新仅选择当前形态的附件。
pub(super) fn candidates(version: &str, portable: Option<bool>) -> impl Iterator<Item = String> {
    packages(version).into_iter().filter(move |name| {
        portable.is_none_or(|mode| mode == name.starts_with("LitBoard-Portable-"))
    })
}

/// 验证便携文件名及安装版路径。
#[test]
fn update_runtime_identity() {
    assert!(portable_name(Path::new("C:/apps/LitBoard-Portable-1.1.0-x64.exe")));
    assert!(!portable_name(Path::new("C:/Portable/LitBoard.exe")));
    assert!(!portable_name(Path::new("LitBoard-Portable-1.1.0-x64.exe.bak")));
}
