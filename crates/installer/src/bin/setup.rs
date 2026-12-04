//! インストーラー。引数 `--worker <依頼>` で起動されたら作業役（管理者権限）として動く。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// 埋め込んだファイル（build.rs が用意する。本体を埋め込まないビルドでは空）
#[cfg(windows)]
static PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.bin"));

#[cfg(windows)]
fn main() -> Result<(), slint::PlatformError> {
    use audio_swapper_installer::{elevate, setup_app, worker};

    let version = env!("CARGO_PKG_VERSION");
    let args: Vec<String> = std::env::args().collect();
    if let [_, flag, request] = args.as_slice()
        && flag == elevate::WORKER_FLAG
    {
        std::process::exit(worker::run(std::path::Path::new(request), PAYLOAD, version));
    }
    setup_app::run(version, !PAYLOAD.is_empty())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("インストーラーは Windows 用です");
}
