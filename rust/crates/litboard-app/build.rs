//! 在 Windows 构建中编译应用图标与版本资源。
#![forbid(unsafe_code)]
use std::{env, fs, path::PathBuf, process::Command};

/// 查找 Windows SDK 资源编译器。
fn compiler() -> PathBuf {
    let root = PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap_or_default());
    fs::read_dir(root.join("Windows Kits/10/bin")).into_iter().flatten().flatten()
        .map(|e| e.path().join("x64/rc.exe")).filter(|p| p.is_file()).max()
        .unwrap_or_else(|| "rc.exe".into())
}

/// 生成包含图标与语义版本信息的 `.rc` 资源脚本。
fn rc_script(ver: &str) -> String {
    let mut n = [0u16; 3];
    for (s, p) in n.iter_mut().zip(ver.split('.')) { *s = p.parse().unwrap_or(0); }
    let quad = format!("{},{},{},0", n[0], n[1], n[2]);
    format!(
        "1 ICON \"icon.ico\"\r\n1 VERSIONINFO\r\nFILEVERSION {quad}\r\nPRODUCTVERSION {quad}\r\n\
         BEGIN BLOCK \"StringFileInfo\" BEGIN BLOCK \"040904B0\" BEGIN\r\n\
         VALUE \"ProductName\", \"LitBoard\"\r\nVALUE \"FileDescription\", \"LitBoard\"\r\n\
         VALUE \"FileVersion\", \"{ver}\"\r\nVALUE \"ProductVersion\", \"{ver}\"\r\n\
         END END BLOCK \"VarFileInfo\" BEGIN VALUE \"Translation\", 0x0409, 1200 END END\r\n"
    )
}

/// 将图标与版本信息链接至主程序。
fn main() {
    println!("cargo:rerun-if-changed=../../../build/icon.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let (res, rc) = (out.join("icon.res"), out.join("icon.rc"));
    fs::copy("../../../build/icon.ico", out.join("icon.ico")).unwrap();
    fs::write(&rc, rc_script(env!("CARGO_PKG_VERSION"))).unwrap();
    let status = Command::new(compiler()).current_dir(out).args(["/nologo", "/fo", "icon.res", "icon.rc"])
        .status().expect("需要 Windows SDK rc.exe");
    assert!(status.success());
    println!("cargo:rustc-link-arg-bin=litboard-app={}", res.display());
}
