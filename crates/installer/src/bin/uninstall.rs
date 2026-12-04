//! アンインストーラー。引数 `--worker <依頼>` で起動されたら作業役（管理者権限）として動く。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
fn main() -> Result<(), slint::PlatformError> {
    use audio_swapper_installer::{elevate, uninstall_app, worker};

    let args: Vec<String> = std::env::args().collect();
    if let [_, flag, request] = args.as_slice()
        && flag == elevate::WORKER_FLAG
    {
        std::process::exit(worker::run(
            std::path::Path::new(request),
            &[],
            env!("CARGO_PKG_VERSION"),
        ));
    }
    match uninstall_app::relaunch_from_temp() {
        Ok(true) => return Ok(()),
        Ok(false) => {}
        Err(e) => return Err(slint::PlatformError::Other(e.to_string())),
    }
    let result = uninstall_app::run();
    uninstall_app::delete_self_if_temp(&args);
    result
}

#[cfg(not(windows))]
fn main() {
    eprintln!("アンインストーラーは Windows 用です");
}
