// リリースビルドではコンソールウィンドウを出さない（デバッグビルドはログ確認のため出す）
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use audio_swapper_desktop::local_service::LocalService;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    audio_swapper_desktop::app::run(LocalService::new()?)?;
    Ok(())
}
